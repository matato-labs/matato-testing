use super::{base_url, default_timeout, json_body, method, pointer, segments, variable};
use crate::contract::{MAX_TIMEOUT_MS, validate_id};
use serde::Deserialize;
use serde_json::Value;
use ureq::http::{HeaderName, HeaderValue, Method, header};

pub(crate) type IdentityKey<'a> = (&'a str, &'a str);
pub(crate) const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";

pub(super) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    primitive: String,
    primitive_id: String,
    pub source: Source,
}

impl Identity {
    pub fn key(&self) -> IdentityKey<'_> {
        (&self.primitive, &self.primitive_id)
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        validate_id(&self.primitive)?;
        validate_id(&self.primitive_id)?;
        match &self.source {
            Source::Env { var } => validate_env(var),
            Source::Endpoint {
                request,
                token_pointer,
            } if pointer(token_pointer) => request.validate(),
            Source::Endpoint { .. } => Err("auth token_pointer must be a JSON Pointer".into()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "snake_case")]
pub(crate) enum Source {
    Env {
        var: String,
    },
    Endpoint {
        request: Box<Login>,
        token_pointer: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthMethod {
    Bearer,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuthRef {
    #[serde(rename = "method")]
    _method: AuthMethod,
    primitive: String,
    primitive_id: String,
}

impl AuthRef {
    pub fn key(&self) -> IdentityKey<'_> {
        (&self.primitive, &self.primitive_id)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Login {
    #[serde(deserialize_with = "method")]
    pub method: Method,
    pub path: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, Input)>,
    #[serde(default)]
    pub query: Vec<(String, String)>,
    #[serde(default, deserialize_with = "json_body")]
    pub body: Option<Value>,
    pub body_text: Option<String>,
    pub body_bytes: Option<Vec<u8>>,
    pub form: Option<Vec<(String, Input)>>,
    pub status: u16,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

impl Login {
    fn validate(&self) -> Result<(), String> {
        self.validate_target()?;
        if !(200..300).contains(&self.status) || !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err("invalid auth status or timeout_ms".into());
        }
        let bodies = [
            self.body.is_some(),
            self.body_text.is_some(),
            self.body_bytes.is_some(),
            self.form.is_some(),
        ];
        if bodies.into_iter().filter(|present| *present).count() > 1 {
            return Err("specify one auth request body".into());
        }
        for (name, value) in &self.headers {
            if HeaderName::from_bytes(name.as_bytes()).is_err()
                || name.eq_ignore_ascii_case(header::HOST.as_str())
            {
                return Err("invalid auth request header".into());
            }
            value.validate()?;
            if let Input::Literal(value) = value {
                let header = HeaderValue::from_str(value)
                    .map_err(|_| "invalid auth request header value")?;
                if !self.valid_form_content_type(name, &header) {
                    return Err("invalid auth form Content-Type".into());
                }
            }
        }
        for (_, value) in self.form.iter().flatten() {
            value.validate()?;
        }
        if let Some(body) = &self.body {
            validate_json(body)?;
        }
        Ok(())
    }

    pub(crate) fn valid_form_content_type(&self, name: &str, value: &HeaderValue) -> bool {
        if self.form.is_none() || !name.eq_ignore_ascii_case(header::CONTENT_TYPE.as_str()) {
            return true;
        }
        value.to_str().is_ok_and(|value| {
            let media_type = value
                .split_once(';')
                .map_or(value, |(media_type, _)| media_type);
            media_type.trim().eq_ignore_ascii_case(FORM_CONTENT_TYPE)
        })
    }

    fn validate_target(&self) -> Result<(), String> {
        match (self.path.as_deref(), self.url.as_deref()) {
            (Some(path), None)
                if path.starts_with('/')
                    && !path.contains(['?', '#', '\\', '\r', '\n'])
                    && segments(path).all(|part| variable(part).is_none()) =>
            {
                Ok(())
            }
            (None, Some(url)) if !url.contains(['#', '\\', ' ', '\r', '\n', '\t']) => {
                base_url(url.split_once('?').map_or(url, |(base, _)| base))?;
                Ok(())
            }
            _ => Err("auth endpoint requires a fixed path or absolute HTTP(S) url".into()),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Input {
    Literal(String),
    Env(EnvRef),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EnvRef {
    pub env: String,
}

impl Input {
    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Literal(_) => Ok(()),
            Self::Env(reference) => validate_env(&reference.env),
        }
    }
}

pub(crate) fn json_env(value: &Value) -> Option<&Value> {
    let fields = value.as_object()?;
    (fields.len() == 1).then(|| fields.get("env")).flatten()
}

fn validate_json(value: &Value) -> Result<(), String> {
    if let Some(name) = json_env(value) {
        return validate_env(name.as_str().unwrap_or_default());
    }
    match value {
        Value::Array(values) => values.iter().try_for_each(validate_json),
        Value::Object(fields) => fields.values().try_for_each(validate_json),
        _ => Ok(()),
    }
}

fn validate_env(name: &str) -> Result<(), String> {
    let mut bytes = name.bytes();
    if bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        Ok(())
    } else {
        Err("auth environment reference requires a variable name".into())
    }
}
