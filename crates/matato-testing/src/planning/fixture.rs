//! The operator supplies this policy independently of the staged draft.

use super::{PlanResult, read_bounded};
use crate::contract::{
    Binding,
    http::{HttpScenario, HttpSuite, Step, path_segment},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, Metadata, OpenOptions},
    path::{Path, PathBuf},
};
use ureq::http::Method;
use url::{Host, Url};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    url: String,
    #[serde(default)]
    get: BTreeSet<String>,
    #[serde(default)]
    resources: BTreeMap<String, String>,
}

pub(super) struct Policy {
    path: PathBuf,
    fixture: Fixture,
    pub digest: String,
    stamp: String,
}

impl Policy {
    pub(super) fn load(path: &Path) -> PlanResult<Self> {
        let (bytes, stamp) = snapshot(path)?;
        let fixture: Fixture =
            serde_json::from_slice(&bytes).map_err(|_| "invalid fixture policy")?;
        if !fixture
            .get
            .iter()
            .chain(fixture.resources.keys())
            .all(|path| literal_path(path))
        {
            return Err("fixture policy paths must be literal HTTP paths");
        }
        let digest = ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Self {
            path: path.to_owned(),
            fixture,
            digest,
            stamp,
        })
    }

    pub(super) fn ticket(&self) -> String {
        format!("{} {}", self.digest, self.stamp)
    }

    pub(super) fn current(&self) -> bool {
        Self::load(&self.path)
            .is_ok_and(|current| current.stamp == self.stamp && current.digest == self.digest)
    }

    pub(super) fn authorize(&self, binding: &Binding, suite: &HttpSuite) -> PlanResult<Url> {
        self.fixture.authorize(binding, suite)
    }
}

fn snapshot(path: &Path) -> PlanResult<(Vec<u8>, String)> {
    let metadata_error = "cannot inspect operator fixture policy";
    let before = stamp(&fs::symlink_metadata(path).map_err(|_| metadata_error)?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| "cannot open operator fixture policy")?;
    if stamp(&file.metadata().map_err(|_| metadata_error)?)? != before {
        return Err("operator fixture policy changed");
    }
    let bytes = read_bounded(&file, 64 * 1024).map_err(|_| "cannot read bounded fixture policy")?;
    if stamp(&fs::symlink_metadata(path).map_err(|_| metadata_error)?)? != before {
        return Err("operator fixture policy changed");
    }
    Ok((bytes, before))
}

fn stamp(meta: &Metadata) -> PlanResult<String> {
    if !meta.is_file() {
        return Err("fixture policy must be a regular file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!(
            "{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec()
        ))
    }
    #[cfg(not(unix))]
    Err("fixture policy requires Unix metadata")
}

impl Fixture {
    fn authorize(&self, binding: &Binding, suite: &HttpSuite) -> PlanResult<Url> {
        let mut selected = Binding::Http {
            url: self.url.clone(),
        };
        selected.normalize()?;
        let Binding::Http { url } = &selected else {
            unreachable!()
        };
        let target = Url::parse(url).map_err(|_| "invalid fixture URL")?;
        let loopback = match target.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if target.scheme() != "http" || !loopback || target.path() != "/" || target.port().is_none()
        {
            return Err(
                "fixture policy requires a numeric HTTP loopback origin with a nondefault port",
            );
        }
        if binding != &selected {
            return Err("candidate binding does not match operator fixture");
        }
        for scenario in &suite.scenarios {
            self.check_scenario(scenario)?;
        }
        Ok(target)
    }

    fn check_scenario(&self, scenario: &HttpScenario) -> PlanResult<()> {
        let mut post = None;
        for step in &scenario.steps {
            match step.method {
                Method::GET if self.get.contains(&step.path) && step.body.is_none() => (),
                Method::POST if post.is_none() && step.body.is_none() => post = Some(step),
                _ => return Err("step is outside the operator fixture policy"),
            }
        }
        match (post, scenario.cleanup.as_ref()) {
            (None, None) => Ok(()),
            (Some(post), Some(cleanup)) if self.paired_cleanup(post, cleanup) => Ok(()),
            _ => Err(
                "writes require operator-authorized resource creation and matching DELETE cleanup",
            ),
        }
    }

    fn paired_cleanup(&self, post: &Step, cleanup: &Step) -> bool {
        let Some(capture) = &post.capture else {
            return false;
        };
        self.resources.get(&post.path) == Some(&capture.pointer)
            && cleanup.path == format!("{}/{{{}}}", post.path, capture.name)
            && cleanup.method == Method::DELETE
            && cleanup.status == 204
            && cleanup.body.is_none()
    }
}

fn literal_path(path: &str) -> bool {
    path == "/"
        || path
            .strip_prefix('/')
            .is_some_and(|rest| rest.split('/').all(path_segment))
}
