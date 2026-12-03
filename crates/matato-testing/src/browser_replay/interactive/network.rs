use super::{policy::Managed, target::Destination};
use crate::browser_replay::{
    IO_BOUND,
    gateway::{RESPONSE_LIMIT, agent, bounded_agent, safe_page_url},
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
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
};
use ureq::http::{Request as Upstream, Response};

const BODY_LIMIT: usize = 64 * 1024;
const OWNER: &str = "x-matato-run-id";
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self'; font-src 'self'; connect-src 'self'; frame-src 'none'; object-src 'none'; worker-src 'none'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

#[derive(Default)]
pub(super) struct Traffic {
    requests: AtomicUsize,
    issue: OnceLock<Diagnostic>,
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

    pub fn charge(&self, limit: usize) -> bool {
        if self.requests.fetch_add(1, Relaxed) < limit {
            return true;
        }
        self.mark(Diagnostic::BrowserRequestLimit);
        false
    }

    pub fn issue(&self) -> Option<Diagnostic> {
        self.issue.get().copied()
    }

    pub fn mark(&self, issue: Diagnostic) {
        let _ = self.issue.set(issue);
    }
}

pub(super) struct Gateway {
    pub target: Arc<Destination>,
    pub traffic: Arc<Traffic>,
    pub frame: String,
    pub run_id: Option<String>,
    pub active: Arc<AtomicBool>,
}

impl Gateway {
    pub async fn handle(&self, route: Route) -> playwright_rs::Result<()> {
        if runtime::is_cancelled() || !self.active.load(Relaxed) || self.traffic.issue().is_some() {
            return route.abort(None).await;
        }
        let bound = self.traffic.remaining().min(IO_BOUND);
        if bound.is_zero() {
            self.traffic.mark(Diagnostic::TransportFailed);
            return route.abort(None).await;
        }
        if !self.traffic.charge(self.target.request_limit()) {
            return route.abort(None).await;
        }
        let request = route.request();
        let Some(upstream) = self.request(&request) else {
            self.traffic.mark(self.target.denial());
            return route.abort(None).await;
        };
        // Deliberately synchronous: no upstream task can outlive teardown.
        let response = bounded_agent(bound)
            .run(upstream)
            .ok()
            .and_then(|response| fulfill(response, request.is_navigation_request()));
        let Some(response) = response else {
            self.traffic.mark(Diagnostic::TransportFailed);
            return route.abort(None).await;
        };
        let result = route.fulfill(response).await;
        if result.is_err() && self.active.load(Relaxed) {
            self.traffic.mark(Diagnostic::TransportFailed);
        }
        result
    }

    fn request(&self, request: &Request) -> Option<Upstream<Vec<u8>>> {
        let mut url = safe_page_url(self.target.origin(), &request.url())?;
        if request.frame()?.guid() != self.frame || url.fragment().is_some() {
            return None;
        }
        let method = request.method();
        let method = method.as_str();
        let body = request.post_data_buffer().unwrap_or_default();
        let mut builder = Upstream::builder().method(method);
        if let Some(run_id) = &self.run_id {
            builder = builder.header(OWNER, run_id);
        }
        // Never resolve the reserved HTTP hostname via ambient DNS or hosts configuration.
        if url.scheme() == "http" && url.host_str() == Some("localhost") {
            let host = url
                .port()
                .map_or_else(|| "localhost".into(), |port| format!("localhost:{port}"));
            builder = builder.header("host", host);
            url.set_host(Some("127.0.0.1")).ok()?;
        }
        let builder = if method == "GET" {
            if !body.is_empty() || !self.target.allows_read(&url) {
                return None;
            }
            builder
        } else {
            if url.query().is_some()
                || body.len() > BODY_LIMIT
                || !self.target.allows_write(method, &url)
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
        builder.uri(url.as_str()).body(body).ok()
    }
}

fn fulfill(mut response: Response<ureq::Body>, navigation: bool) -> Option<FulfillOptions> {
    let status = response.status();
    // A client error can be part of a fetch scenario, but is not a loaded fixture page.
    if !(status.is_success() || !navigation && status.is_client_error()) {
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
            .status(status.as_u16())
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

pub(super) fn prove(target: &Managed, run_id: &str) -> bool {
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
