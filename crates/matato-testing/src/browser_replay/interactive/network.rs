use super::policy::Target;
use crate::browser_replay::{
    IO_BOUND,
    gateway::{REQUEST_LIMIT, RESPONSE_LIMIT, agent, bounded_agent, safe_page_url},
};
use crate::{evidence::Diagnostic, runtime};
use playwright_rs::{
    Request, Route, protocol::FulfillOptions, server::channel_owner::ChannelOwner,
};
use serde::Deserialize;
use std::time::{Duration, Instant};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::Relaxed},
    },
};
use ureq::http::{Request as Upstream, Response};

const BODY_LIMIT: usize = 64 * 1024;
const OWNER: &str = "x-matato-run-id";
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self'; font-src 'self'; connect-src 'self'; frame-src 'none'; object-src 'none'; worker-src 'none'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

#[derive(Default)]
pub(super) struct Traffic {
    requests: AtomicUsize,
    violation: AtomicU8,
    deadline: Mutex<Option<Instant>>,
}

impl Traffic {
    pub fn set_bound(&self, bound: Duration) {
        if let Ok(mut deadline) = self.deadline.lock() {
            *deadline = Some(Instant::now() + bound);
        }
    }

    fn remaining(&self) -> Duration {
        self.deadline
            .lock()
            .ok()
            .and_then(|d| *d)
            .map_or(Duration::ZERO, |d| {
                d.saturating_duration_since(Instant::now())
            })
    }

    pub fn issue(&self) -> Option<Diagnostic> {
        match self.violation.load(Relaxed) {
            1 => Some(Diagnostic::BrowserScopeDenied),
            2 => Some(Diagnostic::TransportFailed),
            _ => None,
        }
    }

    pub fn deny(&self) {
        self.mark(1);
    }

    fn mark(&self, issue: u8) {
        let _ = self.violation.compare_exchange(0, issue, Relaxed, Relaxed);
    }
}

pub(super) struct Gateway {
    pub target: Arc<Target>,
    pub traffic: Arc<Traffic>,
    pub frame: String,
    pub run_id: String,
    pub active: Arc<AtomicBool>,
}

impl Gateway {
    pub async fn handle(&self, route: Route) -> playwright_rs::Result<()> {
        if runtime::is_cancelled() || !self.active.load(Relaxed) || self.traffic.issue().is_some() {
            return route.abort(None).await;
        }
        let bound = self.traffic.remaining().min(IO_BOUND);
        if bound.is_zero() {
            self.traffic.mark(2);
            return route.abort(None).await;
        }
        if let Some(request) = self.request(&route.request()) {
            // Deliberately synchronous on the single-thread replay runtime. There is no
            // detached upstream task that can outlive browser close or fixture teardown.
            if let Some(response) = bounded_agent(bound).run(request).ok().and_then(fulfill) {
                let result = route.fulfill(response).await;
                if result.is_err() && self.active.load(Relaxed) {
                    self.traffic.mark(2);
                }
                return result;
            }
            self.traffic.mark(2);
        } else {
            self.traffic.deny();
        }
        route.abort(None).await
    }

    fn request(&self, request: &Request) -> Option<Upstream<Vec<u8>>> {
        let url = safe_page_url(&self.target.origin, &request.url())?;
        if self.traffic.requests.fetch_add(1, Relaxed) >= REQUEST_LIMIT
            || request.frame()?.guid() != self.frame
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        let method = request.method();
        let method = method.as_str();
        let policy = &self.target.policy;
        let body = request.post_data_buffer().unwrap_or_default();
        let builder = Upstream::builder()
            .method(method)
            .uri(url.as_str())
            .header(OWNER, &self.run_id);
        let builder = if method == "GET" {
            if !body.is_empty() || !policy.get.contains(url.path()) {
                return None;
            }
            builder
        } else {
            if body.len() > BODY_LIMIT
                || !policy
                    .write
                    .get(method)
                    .is_some_and(|paths| paths.contains(url.path()))
            {
                return None;
            }
            let headers = request.headers();
            match headers.get("content-type") {
                Some(kind)
                    if matches!(
                        kind.as_str(),
                        "application/json"
                            | "application/x-www-form-urlencoded"
                            | "text/plain;charset=UTF-8"
                    ) =>
                {
                    builder.header("content-type", kind)
                }
                None if body.is_empty() => builder,
                _ => return None,
            }
        };
        builder.body(body).ok()
    }
}

fn fulfill(mut response: Response<ureq::Body>) -> Option<FulfillOptions> {
    let status = response.status().as_u16();
    if !(200..300).contains(&status) && !(400..500).contains(&status) {
        return None;
    }
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|header| header.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let body = response
        .body_mut()
        .with_config()
        .limit(RESPONSE_LIMIT)
        .read_to_vec()
        .ok()?;
    let headers = HashMap::from([
        ("content-security-policy".into(), CSP.into()),
        ("x-content-type-options".into(), "nosniff".into()),
        ("cache-control".into(), "no-store".into()),
    ]);
    Some(
        FulfillOptions::builder()
            .status(status)
            .content_type(content_type)
            .headers(headers)
            .body(body)
            .build(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    run_id: String,
    state: String,
    synthetic: bool,
}

pub(super) fn prove(target: &Target, run_id: &str) -> bool {
    let Ok(url) = target.origin.join(&target.policy.ready_path) else {
        return false;
    };
    let Ok(mut response) = agent().get(url.as_str()).call() else {
        return false;
    };
    if response.status() != 200 {
        return false;
    }
    let Ok(bytes) = response
        .body_mut()
        .with_config()
        .limit(super::super::PROOF_LIMIT)
        .read_to_vec()
    else {
        return false;
    };
    serde_json::from_slice::<Proof>(&bytes)
        .is_ok_and(|proof| proof.synthetic && proof.run_id == run_id && proof.state == "empty")
}
