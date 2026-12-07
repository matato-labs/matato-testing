//! Safe report projection and private run storage. Never use these summaries for assertions.

use crate::contract::{Cleanup, Revision, ScenarioResult, Status};
use std::{fmt, path::Path, sync::Arc, time::Duration};

pub const TEXT_LIMIT: usize = 1024 * 1024;
const FIELD_LIMIT: usize = 4096;
const SCREENSHOT_LIMIT: usize = 2 * 1024 * 1024;
const SCREENSHOT_TOTAL: usize = 16 * 1024 * 1024;
/// A display label from an ID field, not a sanitizer for arbitrary strings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SafeLabel(String);
impl SafeLabel {
    pub fn id(value: &str) -> Self {
        if value.len() > FIELD_LIMIT {
            return Self("truncated".into());
        }
        let valid = value.split(['.', '-', '_']).all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
        Self(if valid { value } else { "redacted" }.into())
    }

    /// Call only on the parsed selector, never on arbitrary argv.
    pub fn selector(value: &str) -> Self {
        if value == "--all" {
            Self("--all".into())
        } else {
            Self::id(value)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

mod diagnostic;
pub use diagnostic::Diagnostic;

/// Structural observations only. Do not encode secrets as numbers or flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SafeValue {
    Diagnostic(Diagnostic),
    Number(i64),
    Flag(bool),
    Redacted,
    Truncated,
    Unavailable,
    RedactedBytes(usize),
}

impl SafeValue {
    pub fn unknown(observed: Option<&str>) -> Self {
        match observed {
            None => Self::Unavailable,
            Some(s) if s.len() > FIELD_LIMIT => Self::Truncated,
            Some(_) => Self::Redacted,
        }
    }

    /// A count of observed bytes, not the content. `None` means no observation.
    pub fn bytes(observed_len: Option<usize>, truncated: bool) -> Self {
        if truncated {
            Self::Truncated
        } else {
            observed_len.map_or(Self::Unavailable, Self::RedactedBytes)
        }
    }
}

impl fmt::Display for SafeValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Diagnostic(value) => write!(f, "{value}"),
            Self::Number(value) => write!(f, "{value}"),
            Self::Flag(value) => write!(f, "{value}"),
            Self::Redacted => f.write_str("redacted"),
            Self::Truncated => f.write_str("truncated"),
            Self::Unavailable => f.write_str("unavailable"),
            Self::RedactedBytes(n) => write!(f, "redacted ({n} bytes)"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StepKey {
    pub suite_id: SafeLabel,
    pub scope: StepScope,
    pub step_id: SafeLabel,
    pub iteration: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StepScope {
    Scenario(SafeLabel),
    Authentication(SafeLabel),
}

impl StepScope {
    fn label(&self) -> &SafeLabel {
        match self {
            Self::Scenario(label) | Self::Authentication(label) => label,
        }
    }
}

impl StepKey {
    pub(crate) fn authentication(suite_id: &str, (primitive, primitive_id): (&str, &str)) -> Self {
        Self {
            suite_id: SafeLabel::id(suite_id),
            scope: StepScope::Authentication(SafeLabel::id(primitive)),
            step_id: SafeLabel::id(primitive_id),
            iteration: None,
        }
    }

    pub fn new(suite_id: &str, scenario_id: &str, step_id: &str) -> Self {
        Self {
            suite_id: SafeLabel::id(suite_id),
            scope: StepScope::Scenario(SafeLabel::id(scenario_id)),
            step_id: SafeLabel::id(step_id),
            iteration: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Setup,
    Replay,
    Cleanup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepStatus {
    Pass,
    Fail,
    Blocked,
    NotRun,
}

impl From<Status> for StepStatus {
    fn from(status: Status) -> Self {
        match status {
            Status::Pass => Self::Pass,
            Status::Fail => Self::Fail,
            Status::Blocked => Self::Blocked,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MissingReason {
    NotAttempted,
    NotApplicable,
    UnsafeContent,
    CaptureFailed,
    InvalidPng,
    Budget,
    StorageUnavailable,
}

impl fmt::Display for MissingReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAttempted => "not attempted",
            Self::NotApplicable => "not applicable",
            Self::UnsafeContent => "content safety unconfirmed",
            Self::CaptureFailed => "capture failed",
            Self::InvalidPng => "invalid or unsupported PNG",
            Self::Budget => "evidence budget exhausted",
            Self::StorageUnavailable => "artifact storage unavailable",
        })
    }
}

#[derive(Clone, Debug)]
pub enum Artifact {
    Link(Attachment),
    Missing(MissingReason),
}

/// Only `Evidence` issues links, for its own run and step.
#[derive(Clone, Debug)]
pub struct Attachment {
    owner: Arc<()>,
    key: StepKey,
    number: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SafeHeaders {
    /// Only the presence of an allowlisted header is retained, never its raw value.
    pub content_type_present: bool,
    pub content_length_present: bool,
}

#[derive(Clone, Debug)]
pub struct HttpRequest {
    method: &'static str,
    segments: usize,
    pub headers: SafeHeaders,
    pub body: SafeValue,
}

impl HttpRequest {
    /// Supply only an observed request. All path segments are masked, including fixed ones.
    pub fn observed(method: &str, path: &str, headers: SafeHeaders, body: SafeValue) -> Self {
        let method = match method {
            "GET" => "GET",
            "HEAD" => "HEAD",
            "POST" => "POST",
            "PUT" => "PUT",
            "PATCH" => "PATCH",
            "DELETE" => "DELETE",
            "OPTIONS" => "OPTIONS",
            _ => "redacted",
        };
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let segments = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .count();
        Self {
            method,
            segments,
            headers,
            body,
        }
    }

    pub fn method(&self) -> &'static str {
        self.method
    }
    pub fn masked_segments(&self) -> usize {
        self.segments
    }
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: SafeHeaders,
    pub body: SafeValue,
}

#[derive(Clone, Copy, Debug)]
pub enum StdinMode {
    Closed,
}

#[derive(Clone, Debug)]
pub struct CommandEvidence {
    /// Construct this only after observed spawn. No executable, args, or env are retained.
    pub argument_count: usize,
    pub stdin: StdinMode,
    pub stdout: SafeValue,
    pub stderr: SafeValue,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub recipe_assertions_verified: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum BrowserAction {
    Navigate,
    FreshContext,
    Reload,
    Click,
    Fill,
    Select,
    Check,
    Uncheck,
    AssertVisible,
    AssertAbsent,
    AssertText,
    AssertValue,
    AssertUrl,
}

#[derive(Clone, Copy, Debug)]
pub enum WebSocketAction {
    Connect,
    Send,
    Receive,
    Close,
}

#[derive(Clone, Debug)]
pub enum StepPayload {
    Authentication {
        http_status: Option<u16>,
    },
    None(MissingReason),
    Http {
        request: Option<HttpRequest>,
        response: Option<HttpResponse>,
    },
    Command(CommandEvidence),
    WebSocket {
        action: WebSocketAction,
        message: Option<SafeValue>,
    },
    Browser {
        action: BrowserAction,
        screenshot: Artifact,
    },
    RecipeReported,
}

#[derive(Clone, Debug)]
pub struct StepEvidence {
    pub key: StepKey,
    pub phase: Phase,
    pub elapsed: Option<Duration>,
    pub status: StepStatus,
    pub detail: Option<SafeValue>,
    pub expected: Option<SafeValue>,
    pub actual: Option<SafeValue>,
    pub payload: StepPayload,
}

impl StepEvidence {
    pub fn not_run(key: StepKey, phase: Phase) -> Self {
        Self {
            key,
            phase,
            elapsed: None,
            status: StepStatus::NotRun,
            detail: None,
            expected: None,
            actual: None,
            payload: StepPayload::None(MissingReason::NotAttempted),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SafeScenarioResult {
    pub id: SafeLabel,
    pub status: StepStatus,
    pub elapsed: Option<Duration>,
    pub detail: Option<SafeValue>,
    pub failing_step: Option<SafeLabel>,
    pub expected: Option<SafeValue>,
    pub actual: Option<SafeValue>,
}

pub(crate) type ScenarioProgress<'a> = &'a (dyn Fn(&SafeScenarioResult) + Sync);

impl SafeScenarioResult {
    /// Call only after verifying the V1 result envelope and process exit agreement.
    pub fn from_verified_recipe(result: &ScenarioResult, elapsed: Option<Duration>) -> Self {
        let redact = |value: Option<&str>| value.map(|s| SafeValue::unknown(Some(s)));
        Self {
            id: SafeLabel::id(&result.scenario_id),
            status: result.status.into(),
            elapsed,
            detail: redact(result.detail.as_deref()),
            failing_step: result
                .failing_step
                .as_ref()
                .map(|_| SafeLabel::id("recipe-reported-step")),
            expected: redact(result.expected.as_deref()),
            actual: redact(result.actual.as_deref()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SuiteOutcome {
    pub scenarios: Vec<SafeScenarioResult>,
    pub cleanup: Cleanup,
    pub diagnostic: Option<Diagnostic>,
}

#[derive(Clone, Debug)]
pub struct SafeRevision {
    commit: Option<String>,
    pub branch: Option<SafeLabel>,
    pub clean: bool,
}

impl From<&Revision> for SafeRevision {
    fn from(rev: &Revision) -> Self {
        let valid = matches!(rev.commit.len(), 40 | 64)
            && rev
                .commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        Self {
            commit: valid.then(|| rev.commit.clone()),
            branch: rev.branch.as_deref().map(SafeLabel::id),
            clean: rev.clean,
        }
    }
}

impl SafeRevision {
    pub fn commit(&self) -> Option<&str> {
        self.commit.as_deref()
    }
}

pub use crate::report::{ReportError, new_run_id};
pub struct Evidence {
    pub(crate) run_id: String,
    dir: Option<storage::RunDir>,
    screenshot_root: Option<std::path::PathBuf>,
    owner: Arc<()>,
    pub(crate) steps: Vec<StepEvidence>,
    remaining: usize,
    pub(crate) omitted: usize,
    pub(crate) first_omitted_error: Option<StepEvidence>,
    screenshot_bytes: usize,
    screenshots: u64,
}

impl Evidence {
    pub fn open(root: &Path, run_id: &str) -> Result<Self, ReportError> {
        if run_id.len() != 32
            || !run_id
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(ReportError::InvalidRunId);
        }
        Ok(Self {
            dir: Some(storage::RunDir::open(root, run_id)?),
            ..Self::transient(run_id)
        })
    }

    pub(crate) fn for_execution(root: &Path, run_id: &str) -> Self {
        Self {
            screenshot_root: Some(root.into()),
            ..Self::transient(run_id)
        }
    }

    fn transient(run_id: &str) -> Self {
        Self {
            run_id: run_id.into(),
            dir: None,
            screenshot_root: None,
            owner: Arc::new(()),
            steps: Vec::new(),
            remaining: TEXT_LIMIT - 16 * 1024,
            omitted: 0,
            first_omitted_error: None,
            screenshot_bytes: 0,
            screenshots: 0,
        }
    }

    fn step_cost(key: &StepKey) -> usize {
        // Charge owned data, including the duplicate key in a screenshot link.
        let labels = [&key.suite_id, key.scope.label(), &key.step_id];
        512 + 2 * labels.iter().map(|s| s.as_str().len()).sum::<usize>()
    }

    pub fn record(&mut self, mut step: StepEvidence) {
        if step.status == StepStatus::NotRun {
            step = StepEvidence::not_run(step.key, step.phase);
        }
        let cost = Self::step_cost(&step.key);
        if self.omitted == 0 && cost <= self.remaining {
            self.remaining -= cost;
            self.steps.push(step);
        } else {
            self.omitted = self.omitted.saturating_add(1);
            if self.first_omitted_error.is_none()
                && matches!(step.status, StepStatus::Fail | StepStatus::Blocked)
            {
                self.first_omitted_error = Some(step);
            }
        }
    }

    /// The adapter must confirm fixture/viewport safety and mask sensitive content first.
    /// This validates a bounded PNG container; it does not inspect pixels for secrets.
    pub fn screenshot(&mut self, key: &StepKey, sanitized_png: &[u8]) -> Artifact {
        let len = sanitized_png.len();
        if len > SCREENSHOT_LIMIT
            || self.screenshot_bytes + len > SCREENSHOT_TOTAL
            || self.omitted > 0
            || Self::step_cost(key) > self.remaining
        {
            return Artifact::Missing(MissingReason::Budget);
        }
        if !png(sanitized_png) {
            return Artifact::Missing(MissingReason::InvalidPng);
        }
        if let Some(root) = self.screenshot_root.take() {
            self.dir = storage::RunDir::open(&root, &self.run_id).ok();
        }
        let Some(dir) = &mut self.dir else {
            return Artifact::Missing(MissingReason::StorageUnavailable);
        };
        let number = self.screenshots + 1;
        if dir
            .attachment(&attachment_name(number), sanitized_png)
            .is_err()
        {
            return Artifact::Missing(MissingReason::StorageUnavailable);
        }
        self.screenshots = number;
        self.screenshot_bytes += len;
        Artifact::Link(Attachment {
            owner: self.owner.clone(),
            key: key.clone(),
            number,
        })
    }

    pub(crate) fn has_screenshots(&self) -> bool {
        self.screenshots != 0
    }

    pub(crate) fn link(&self, key: &StepKey, link: &Attachment) -> Option<String> {
        let name = attachment_name(link.number);
        (Arc::ptr_eq(&self.owner, &link.owner)
            && key == &link.key
            && self.dir.as_ref().is_some_and(|dir| dir.completed(&name)))
        .then_some(name)
    }

    pub(crate) fn commit(self, text: &str) -> Result<std::path::PathBuf, ReportError> {
        self.dir
            .ok_or(ReportError::WriteReport)?
            .commit(text.as_bytes())
    }
}

fn attachment_name(number: u64) -> String {
    format!("screenshot-{number:06}.png")
}

mod png;
use png::png;
mod latest;
pub(crate) use latest::replace_latest;

#[cfg(target_os = "linux")]
mod storage;
#[cfg(not(target_os = "linux"))]
#[path = "evidence/storage_unavailable.rs"]
mod storage;
