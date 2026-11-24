use super::{IO_BOUND, PROOF_LIMIT};
use crate::{
    contract::browser::{BrowserBinding, BrowserSuite, relative_url},
    runtime,
};
use playwright_rs::{protocol::FulfillOptions, server::channel_owner::ChannelOwner};
use serde::Deserialize;
use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use ureq::Agent;
use ureq::http::Request;
use url::Url;

const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;
const REQUEST_LIMIT: usize = 64;

#[derive(Clone)]
pub(super) struct Gateway {
    pub(super) origin: Url,
    pub(super) get_only: Option<Arc<BTreeSet<String>>>,
    pub(super) frame: String,
    pub(super) violated: Arc<AtomicBool>,
    pub(super) requests: Arc<AtomicUsize>,
}

impl Gateway {
    pub(super) async fn handle(&self, route: playwright_rs::Route) -> playwright_rs::Result<()> {
        let request = route.request();
        if let Some(request) = self.request(&request) {
            let result = tokio::task::spawn_blocking(move || {
                let response = agent().run(request).ok()?;
                recorded_response(response)
            })
            .await;
            if let Ok(Some(response)) = result {
                let result = route.fulfill(response).await;
                if result.is_err() {
                    self.violated.store(true, Ordering::Release);
                }
                return result;
            }
        }
        self.violated.store(true, Ordering::Release);
        route.abort(None).await
    }

    fn request(&self, request: &playwright_rs::Request) -> Option<Request<Vec<u8>>> {
        let url = safe_page_url(&self.origin, &request.url())?;
        let body = request.post_data_buffer().unwrap_or_default();
        let method = request.method();
        if runtime::is_cancelled()
            || self.violated.load(Ordering::Acquire)
            || self.requests.fetch_add(1, Ordering::Relaxed) >= REQUEST_LIMIT
            || request.frame()?.guid() != self.frame
            || !matches!(method.as_str(), "GET" | "POST")
            || body.len() > PROOF_LIMIT as usize
        {
            return None;
        }
        if let Some(paths) = &self.get_only
            && (method != "GET"
                || !body.is_empty()
                || url.query().is_some()
                || !paths.contains(url.path()))
        {
            return None;
        }
        let mut outgoing = Request::builder().method(method.as_str()).uri(url.as_str());
        if method == "POST" {
            let headers = request.headers();
            let content_type = headers.get("content-type")?;
            if content_type != "application/x-www-form-urlencoded" {
                return None;
            }
            outgoing = outgoing.header("content-type", content_type);
        }
        outgoing.body(body).ok()
    }
}

fn recorded_response(mut response: ureq::http::Response<ureq::Body>) -> Option<FulfillOptions> {
    let status = response.status().as_u16();
    // Never forward redirects, cookies, cache directives or browser-control headers.
    if !(200..300).contains(&status) {
        return None;
    }
    let content_type = response
        .headers()
        .get("content-type")?
        .to_str()
        .ok()?
        .to_owned();
    let body = response
        .body_mut()
        .with_config()
        .limit(RESPONSE_LIMIT)
        .read_to_vec()
        .ok()?;
    let headers = HashMap::from([
        ("content-security-policy".into(), "default-src 'self'; script-src 'none'; style-src 'self' 'unsafe-inline'; connect-src 'none'; frame-src 'none'; object-src 'none'; worker-src 'none'; form-action 'self'; base-uri 'none'".into()),
        ("x-content-type-options".into(), "nosniff".into()),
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

fn agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(IO_BOUND))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureProof {
    fixture: String,
    state: String,
    synthetic: bool,
}

pub(super) fn prove(suite: &BrowserSuite, binding: &BrowserBinding) -> bool {
    let Some(target) = relative_url(binding.origin(), &suite.fixture_check_path) else {
        return false;
    };
    let Ok(mut response) = agent().get(target.as_str()).call() else {
        return false;
    };
    if response.status() != 200 {
        return false;
    }
    let Ok(body) = response
        .body_mut()
        .with_config()
        .limit(PROOF_LIMIT)
        .read_to_vec()
    else {
        return false;
    };
    serde_json::from_slice::<FixtureProof>(&body).is_ok_and(|proof| {
        proof.fixture == binding.fixture() && proof.state == "empty" && proof.synthetic
    })
}

pub(super) fn safe_page_url(origin: &Url, candidate: &str) -> Option<Url> {
    let url = Url::parse(candidate).ok()?;
    (url.scheme() == origin.scheme()
        && url.origin() == origin.origin()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}
