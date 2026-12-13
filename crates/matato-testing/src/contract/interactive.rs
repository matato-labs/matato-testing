//! Direct browser suites declare actions, never a target or executable code.
use super::{
    Bindings, UNUSED_BINDING,
    browser::{Selector, parse_origin},
    http::{literal_path, path_segment},
    validate_id,
};
use serde::Deserialize;
use std::collections::BTreeSet;
use url::{Host, Url};

#[derive(Debug)]
pub struct Suite {
    pub id: String,
    pub target: Target,
    pub scenarios: Vec<Scenario>,
}

#[derive(Debug)]
pub enum Target {
    Managed(String),
    Existing(Url),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    #[serde(rename = "kind")]
    _kind: Kind,
    id: String,
    #[serde(default, deserialize_with = "present_string")]
    fixture: Option<String>,
    pub(super) scenarios: Vec<Scenario>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    InteractiveBrowser,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub id: String,
    pub(super) description: Option<String>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
pub struct Step {
    pub id: String,
    pub(super) description: Option<String>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Navigate { path: String },
    FreshContext { path: String },
    Reload,
    Click { selector: Selector },
    Fill { selector: Selector, value: String },
    Select { selector: Selector, value: String },
    Check { selector: Selector },
    Uncheck { selector: Selector },
    AssertVisible { selector: Selector },
    AssertAbsent { selector: Selector },
    AssertText { selector: Selector, text: String },
    AssertValue { selector: Selector, value: String },
    AssertUrl { path: String },
}

fn present_string<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

fn default_timeout() -> u64 {
    super::browser::DEFAULT_TIMEOUT_MS
}

impl Manifest {
    pub(super) fn parse(bytes: &[u8], id: &str) -> Result<Self, &'static str> {
        let invalid = "invalid interactive browser manifest";
        let wire: Self = serde_json::from_slice(bytes).map_err(|_| invalid)?;
        if wire.fixture.as_deref().is_some_and(|id| !valid_id(id))
            || wire.id != id
            || !valid_id(id)
            || !(1..=16).contains(&wire.scenarios.len())
        {
            return Err(invalid);
        }
        let mut ids = BTreeSet::new();
        if !wire
            .scenarios
            .iter()
            .all(|s| ids.insert(&s.id) && s.valid())
        {
            return Err(invalid);
        }
        Ok(wire)
    }

    pub(super) fn bind(self, bindings: &Bindings) -> Result<Suite, &'static str> {
        let target = match self.fixture {
            Some(fixture) => {
                if bindings.origin.is_some() {
                    return Err(UNUSED_BINDING);
                }
                let supplied = bindings
                    .fixture
                    .as_ref()
                    .ok_or("interactive browser suite requires --fixture")?;
                if supplied != &fixture {
                    return Err("interactive browser fixture does not match manifest");
                }
                Target::Managed(fixture)
            }
            None => {
                if bindings.fixture.is_some() {
                    return Err(UNUSED_BINDING);
                }
                let origin = bindings
                    .origin
                    .as_deref()
                    .ok_or("interactive browser suite requires --origin")?;
                Target::Existing(existing_origin(origin).ok_or("invalid browser origin")?)
            }
        };
        Ok(Suite {
            id: self.id,
            target,
            scenarios: self.scenarios,
        })
    }
}

fn existing_origin(value: &str) -> Option<Url> {
    let url = parse_origin(value)?;
    let trusted_transport = url.scheme() == "https"
        || match url.host()? {
            Host::Domain(host) => host == "localhost",
            Host::Ipv4(ip) => ip.is_loopback(),
            Host::Ipv6(ip) => ip.is_loopback(),
        };
    trusted_transport.then_some(url)
}

pub(crate) fn literal_target(target: &str) -> bool {
    let (path, query) = target
        .split_once('?')
        .map_or((target, None), |(path, query)| (path, Some(query)));
    // Validate without one final slash, but never turn "//" into a valid root.
    let path = path
        .strip_suffix('/')
        .filter(|base| base.len() > 1)
        .unwrap_or(path);
    target.len() <= 512 && literal_path(path) && query.is_none_or(literal_query)
}

fn literal_query(query: &str) -> bool {
    let mut keys = BTreeSet::new();
    query.split('&').all(|pair| {
        pair.split_once('=').is_some_and(|(key, value)| {
            path_segment(key) && (value.is_empty() || path_segment(value)) && keys.insert(key)
        })
    })
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64 && id != "runtime" && validate_id(id).is_ok()
}

impl Scenario {
    fn valid(&self) -> bool {
        let mut ids = BTreeSet::new();
        valid_id(&self.id)
            && (1..=64).contains(&self.steps.len())
            && self
                .steps
                .first()
                .is_some_and(|s| matches!(s.action, Action::Navigate { .. }))
            && self.steps.iter().any(|s| s.action.is_assertion())
            && self.steps.iter().all(|s| {
                valid_id(&s.id)
                    && ids.insert(&s.id)
                    && (1..=30_000).contains(&s.timeout_ms)
                    && s.action.valid()
            })
    }
}

impl Action {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Navigate { .. } => "navigate",
            Self::FreshContext { .. } => "fresh_context",
            Self::Reload => "reload",
            Self::Click { .. } => "click",
            Self::Fill { .. } => "fill",
            Self::Select { .. } => "select",
            Self::Check { .. } => "check",
            Self::Uncheck { .. } => "uncheck",
            Self::AssertVisible { .. } => "assert_visible",
            Self::AssertAbsent { .. } => "assert_absent",
            Self::AssertText { .. } => "assert_text",
            Self::AssertValue { .. } => "assert_value",
            Self::AssertUrl { .. } => "assert_url",
        }
    }

    pub(crate) fn path(&self) -> Option<&str> {
        match self {
            Self::Navigate { path } | Self::FreshContext { path } | Self::AssertUrl { path } => {
                Some(path)
            }
            _ => None,
        }
    }

    pub(crate) fn selector(&self) -> Option<&Selector> {
        match self {
            Self::Click { selector }
            | Self::Fill { selector, .. }
            | Self::Select { selector, .. }
            | Self::Check { selector }
            | Self::Uncheck { selector }
            | Self::AssertVisible { selector }
            | Self::AssertAbsent { selector }
            | Self::AssertText { selector, .. }
            | Self::AssertValue { selector, .. } => Some(selector),
            _ => None,
        }
    }

    fn is_assertion(&self) -> bool {
        matches!(
            self,
            Self::AssertVisible { .. }
                | Self::AssertAbsent { .. }
                | Self::AssertText { .. }
                | Self::AssertValue { .. }
                | Self::AssertUrl { .. }
        )
    }

    fn valid(&self) -> bool {
        let literal = |value: &str| value.len() <= 4096 && !value.contains('\0');
        self.path().is_none_or(literal_target)
            && self.selector().is_none_or(|s| match s {
                Selector::TestId { test_id } => !test_id.is_empty() && literal(test_id),
                Selector::Role { name, .. } => !name.is_empty() && literal(name),
            })
            && match self {
                Self::Fill { value, .. }
                | Self::Select { value, .. }
                | Self::AssertValue { value, .. } => literal(value),
                Self::AssertText { text, .. } => literal(text),
                _ => true,
            }
    }
}
