use super::{Captures, Issue};
use crate::contract::http;
use serde_json::Value;
use std::{io::Read, time::Duration};
use ureq::{
    Agent, Body,
    http::{Request, Response},
};
use url::Url;

pub(super) const BODY_LIMIT: u64 = 1024 * 1024;

pub(super) fn resolve_endpoint(
    target: &Url,
    path: &str,
    absolute: Option<&str>,
    query: &[(String, String)],
    captured: &Captures,
) -> Option<Url> {
    let mut url = if let Some(url) = absolute {
        Url::parse(url).ok()?
    } else {
        let mut url = target.clone();
        url.set_path(&request_path(path, target, captured)?);
        url
    };
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Some(url)
}

fn request_path(relative: &str, target: &Url, captured: &Captures) -> Option<String> {
    let mut path = target.path().trim_end_matches('/').to_owned();
    for segment in relative.strip_prefix('/')?.split('/') {
        path.push('/');
        if let Some(name) = http::variable(segment) {
            path.push_str(&capture_segment(captured.get(name)?)?);
        } else {
            path.push_str(segment);
        }
    }
    Some(path)
}

pub(super) fn capture_segment(value: &Value) -> Option<String> {
    let id = match value {
        Value::String(id) => id.clone(),
        Value::Number(id) if id.is_u64() => id.to_string(),
        _ => return None,
    };
    http::path_segment(&id).then_some(id)
}

pub(super) fn send(request: Request<Vec<u8>>, timeout: Duration) -> Result<Response<Body>, Issue> {
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into();
    agent.run(request).map_err(|_| Issue::transport())
}

pub(super) fn read_body(response: &mut Response<Body>) -> Result<Vec<u8>, Issue> {
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(BODY_LIMIT + 1)
        .read_to_end(&mut body)
        .map_err(|_| Issue::transport())?;
    Ok(body)
}
