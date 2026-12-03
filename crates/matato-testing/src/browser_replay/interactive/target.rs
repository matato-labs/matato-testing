use super::policy::Managed;
use crate::{browser_replay::gateway::safe_page_url, evidence::Diagnostic};
use url::Url;

pub(super) enum Destination {
    Managed(Box<Managed>),
    Existing(Url),
}

impl Destination {
    pub fn managed(&self) -> Option<&Managed> {
        match self {
            Self::Managed(fixture) => Some(fixture),
            Self::Existing(_) => None,
        }
    }

    pub fn origin(&self) -> &Url {
        match self {
            Self::Managed(fixture) => &fixture.origin,
            Self::Existing(origin) => origin,
        }
    }

    pub fn denial(&self) -> Diagnostic {
        match self {
            Self::Managed(_) => Diagnostic::BrowserScopeDenied,
            Self::Existing(_) => Diagnostic::BrowserOriginDenied,
        }
    }

    pub fn request_limit(&self) -> usize {
        match self {
            Self::Managed(fixture) => fixture.policy.request_limit,
            Self::Existing(_) => 128,
        }
    }

    pub fn allows_read(&self, url: &Url) -> bool {
        match self {
            Self::Managed(fixture) => fixture.policy.allows_read(url),
            Self::Existing(_) => url.as_str().len() <= 4096,
        }
    }

    pub fn allows_write(&self, method: &str, url: &Url) -> bool {
        match self {
            Self::Managed(fixture) => fixture
                .policy
                .write
                .get(method)
                .is_some_and(|paths| paths.contains(url.path())),
            Self::Existing(_) => {
                url.as_str().len() <= 4096 && matches!(method, "POST" | "PUT" | "PATCH" | "DELETE")
            }
        }
    }

    pub fn closes_offline(&self, candidate: &str) -> bool {
        let Ok(mut url) = Url::parse(candidate) else {
            return false;
        };
        let scheme = match url.scheme() {
            "ws" => "http",
            "wss" => "https",
            _ => return false,
        };
        url.set_scheme(scheme).is_ok()
            && safe_page_url(self.origin(), url.as_str()).is_some()
            && url.fragment().is_none()
            && self
                .managed()
                .is_none_or(|fixture| fixture.policy.closes_offline(url.path()))
    }
}
