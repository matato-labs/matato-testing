use super::{Capture, MAX_TIMEOUT_MS, default_timeout, pointer, valid_header, validate_id};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketStep {
    pub id: String,
    #[serde(default, rename = "description")]
    _description: serde::de::IgnoredAny,
    pub connection: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    pub websocket: Action,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Connect {
        url: String,
        #[serde(default)]
        headers: Vec<(String, String)>,
    },
    Send {
        message: Message,
    },
    Receive(Expectation),
    Close,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expectation {
    pub text: Option<String>,
    pub bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub json: BTreeMap<String, Value>,
    #[serde(default)]
    pub json_captures: BTreeMap<String, String>,
    pub capture: Option<Capture>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Message {
    Text(String),
    Json(Value),
    Bytes(Vec<u8>),
}

impl SocketStep {
    pub(super) fn validate(
        &self,
        open: &mut BTreeSet<String>,
        captures: &BTreeSet<&str>,
    ) -> Result<(), String> {
        validate_id(&self.connection)?;
        if !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err("invalid WebSocket timeout_ms".into());
        }
        if let Action::Connect { url, headers } = &self.websocket {
            socket_url(url)?;
            if headers
                .iter()
                .any(|(name, value)| !valid_header(name, value))
            {
                return Err("invalid WebSocket handshake header".into());
            }
            return if open.insert(self.connection.clone()) {
                Ok(())
            } else {
                Err("WebSocket connection is already open".into())
            };
        }
        if !open.contains(self.connection.as_str()) {
            return Err("WebSocket step requires an open connection".into());
        }
        self.validate_action(open, captures)
    }

    fn validate_action(
        &self,
        open: &mut BTreeSet<String>,
        captures: &BTreeSet<&str>,
    ) -> Result<(), String> {
        match &self.websocket {
            Action::Close => {
                open.remove(self.connection.as_str());
                Ok(())
            }
            Action::Receive(expectation) => expectation.validate(captures),
            _ => Ok(()),
        }
    }

    pub(super) fn capture(&self) -> Option<&Capture> {
        match &self.websocket {
            Action::Receive(expectation) => expectation.capture.as_ref(),
            _ => None,
        }
    }
}

impl Expectation {
    fn validate(&self, captures: &BTreeSet<&str>) -> Result<(), String> {
        let modes = [
            self.text.is_some(),
            self.bytes.is_some(),
            !self.json.is_empty() || !self.json_captures.is_empty() || self.capture.is_some(),
        ];
        if modes.into_iter().filter(|mode| *mode).count() > 1
            || !self.json.keys().all(|field| pointer(field))
            || !self
                .json_captures
                .iter()
                .all(|(field, name)| pointer(field) && captures.contains(name.as_str()))
            || self
                .capture
                .as_ref()
                .is_some_and(|capture| !pointer(&capture.pointer))
        {
            return Err("WebSocket receive requires one match mode and valid JSON Pointers".into());
        }
        Ok(())
    }
}

pub(crate) fn socket_url(value: &str) -> Result<Url, &'static str> {
    let url = Url::parse(value).map_err(|_| "invalid WebSocket URL")?;
    if !matches!(url.scheme(), "ws" | "wss")
        || !value.starts_with(&format!("{}://", url.scheme()))
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || value.contains(['\\', ' ', '\n', '\r', '\t'])
    {
        return Err("expected an absolute ws or wss URL without credentials or fragment");
    }
    Ok(url)
}
