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
        if value == "*" {
            Self("*".into())
        } else {
            Self::id(value)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Diagnostic {
    InvalidManifest,
    ApprovalRequired,
    InvalidApproval,
    MissingBinding,
    BindingMismatch,
    ExcludedNoBinding,
    NoEligibleSuites,
    FixtureUnavailable,
    PlatformUnavailable,
    PreconditionFailed,
    SetupFailed,
    TransportFailed,
    SupervisionFailed,
    InvalidRecipeResult,
    AssertionMismatch,
    CleanupFailed,
    Cancelled,
    ProvenanceUnavailable,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidManifest => "invalid or unsupported suite manifest",
            Self::ApprovalRequired => "suite approval required",
            Self::InvalidApproval => "invalid or mismatched suite approval",
            Self::MissingBinding => "required binding missing",
            Self::BindingMismatch => "binding is invalid or does not match",
            Self::ExcludedNoBinding => "excluded: no binding for this format",
            Self::NoEligibleSuites => "no eligible suites",
            Self::FixtureUnavailable => "fixture unavailable",
            Self::PlatformUnavailable => "platform unavailable",
            Self::PreconditionFailed => "precondition failed",
            Self::SetupFailed => "setup failed",
            Self::TransportFailed => "transport failed",
            Self::SupervisionFailed => "process supervision failed",
            Self::InvalidRecipeResult => "invalid recipe result",
            Self::AssertionMismatch => "assertion mismatch",
            Self::CleanupFailed => "cleanup failed",
            Self::Cancelled => "run cancelled",
            Self::ProvenanceUnavailable => "Git provenance unavailable",
        })
    }
}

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
    pub scenario_id: SafeLabel,
    pub step_id: SafeLabel,
}

impl StepKey {
    pub fn new(suite_id: &str, scenario_id: &str, step_id: &str) -> Self {
        Self {
            suite_id: SafeLabel::id(suite_id),
            scenario_id: SafeLabel::id(scenario_id),
            step_id: SafeLabel::id(step_id),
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
    Fill,
    Click,
    AssertVisible,
    AssertText,
    AssertUrl,
}

#[derive(Clone, Debug)]
pub enum StepPayload {
    None(MissingReason),
    Http {
        request: Option<HttpRequest>,
        response: Option<HttpResponse>,
    },
    Command(CommandEvidence),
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

impl SafeScenarioResult {
    /// Call only after verifying the V1 result envelope and process exit agreement.
    pub fn from_verified_recipe(result: &ScenarioResult, elapsed: Option<Duration>) -> Self {
        let redact = |value: Option<&str>| value.map(|s| SafeValue::unknown(Some(s)));
        Self {
            id: SafeLabel::id(&result.scenario_id),
            status: result.status.into(),
            elapsed,
            detail: redact(result.detail.as_deref()),
            failing_step: result.failing_step.as_deref().map(SafeLabel::id),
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
    dir: storage::RunDir,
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
            run_id: run_id.into(),
            dir: storage::RunDir::open(root, run_id)?,
            owner: Arc::new(()),
            steps: Vec::new(),
            remaining: TEXT_LIMIT - 16 * 1024,
            omitted: 0,
            first_omitted_error: None,
            screenshot_bytes: 0,
            screenshots: 0,
        })
    }

    pub fn record(&mut self, mut step: StepEvidence) {
        if step.status == StepStatus::NotRun {
            step = StepEvidence::not_run(step.key, step.phase);
        }
        // Charge owned data (including the duplicate key in a screenshot link).
        let labels = [&step.key.suite_id, &step.key.scenario_id, &step.key.step_id];
        let cost = 512 + 2 * labels.iter().map(|s| s.as_str().len()).sum::<usize>();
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
        {
            return Artifact::Missing(MissingReason::Budget);
        }
        if !png(sanitized_png) {
            return Artifact::Missing(MissingReason::InvalidPng);
        }
        self.screenshots += 1;
        let number = self.screenshots;
        if self
            .dir
            .attachment(&attachment_name(number), sanitized_png)
            .is_err()
        {
            return Artifact::Missing(MissingReason::StorageUnavailable);
        }
        self.screenshot_bytes += len;
        Artifact::Link(Attachment {
            owner: self.owner.clone(),
            key: key.clone(),
            number,
        })
    }

    pub(crate) fn link(&self, key: &StepKey, link: &Attachment) -> Option<String> {
        let name = attachment_name(link.number);
        (Arc::ptr_eq(&self.owner, &link.owner) && key == &link.key && self.dir.completed(&name))
            .then_some(name)
    }

    pub(crate) fn commit(self, text: &str) -> Result<std::path::PathBuf, ReportError> {
        self.dir.commit(text.as_bytes())
    }
}

fn attachment_name(number: u64) -> String {
    format!("screenshot-{number:06}.png")
}

fn png(mut bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return false;
    };
    bytes = rest;
    let mut header = false;
    let mut data = false;
    while bytes.len() >= 12 {
        let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        if len > bytes.len() - 12 {
            return false;
        }
        let content = &bytes[8..8 + len];
        match &bytes[4..8] {
            b"IHDR" if !header && len == 13 => {
                header = content[..8]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|dim| (1..=4096).contains(&u32::from_be_bytes(*dim)));
                if !header {
                    return false;
                }
            }
            b"IDAT" if header && len > 0 => data = true,
            b"IEND" => return header && data && len == 0 && bytes.len() == 12,
            b"PLTE" | b"tRNS" | b"sRGB" | b"gAMA" | b"cHRM" | b"pHYs" if header && !data => (),
            _ => return false,
        }
        bytes = &bytes[12 + len..];
    }
    false
}

#[cfg(target_os = "linux")]
mod storage {
    use super::ReportError;
    use std::{
        collections::HashMap,
        fs::{self, DirBuilder, File, Metadata, OpenOptions},
        io::{self, Write},
        os::{
            fd::AsRawFd,
            unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
    };

    pub(super) struct RunDir {
        root: PathBuf,
        id: String,
        handle: File,
        attachments: HashMap<String, (u64, u64, u64)>,
    }

    fn identity(meta: &Metadata) -> (u64, u64, u64) {
        (meta.dev(), meta.ino(), meta.len())
    }

    fn child(dir: &File, name: &str) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name)
    }

    fn directory(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
    }

    fn parents(root: &Path, create: bool) -> io::Result<File> {
        let mut dir = directory(root)?;
        for name in [".matato-testing", "results", "runs"] {
            let path = child(&dir, name);
            if create {
                match DirBuilder::new().mode(0o700).create(&path) {
                    Ok(()) => (),
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(err) => return Err(err),
                }
            }
            dir = directory(&path)?;
        }
        Ok(dir)
    }

    impl RunDir {
        pub(super) fn open(root: &Path, id: &str) -> Result<Self, ReportError> {
            directory(root).map_err(|_| ReportError::UnsafeDirectory)?;
            let root = root
                .canonicalize()
                .map_err(|_| ReportError::UnsafeDirectory)?;
            let parent = parents(&root, true).map_err(|_| ReportError::UnsafeDirectory)?;
            let path = child(&parent, id);
            DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|_| ReportError::CreateRun)?;
            let handle = directory(&path).map_err(|_| ReportError::CreateRun)?;
            Ok(Self {
                root,
                id: id.into(),
                handle,
                attachments: HashMap::new(),
            })
        }

        fn write_new(&self, name: &str, bytes: &[u8]) -> io::Result<Metadata> {
            let path = child(&self.handle, name);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?;
            let result = file.write_all(bytes).and_then(|()| file.metadata());
            if result.is_err() {
                let _ = fs::remove_file(&path);
            }
            result
        }

        pub(super) fn attachment(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
            let meta = self.write_new(name, bytes)?;
            self.attachments.insert(name.into(), identity(&meta));
            Ok(())
        }

        pub(super) fn completed(&self, name: &str) -> bool {
            fs::symlink_metadata(child(&self.handle, name)).is_ok_and(|meta| {
                meta.is_file()
                    && meta.nlink() == 1
                    && self.attachments.get(name) == Some(&identity(&meta))
            })
        }

        fn still_visible(&self) -> io::Result<bool> {
            let parent = parents(&self.root, false)?;
            let observed = directory(&child(&parent, &self.id))?.metadata()?;
            let expected = self.handle.metadata()?;
            Ok((observed.dev(), observed.ino()) == (expected.dev(), expected.ino()))
        }

        pub(super) fn commit(self, bytes: &[u8]) -> Result<PathBuf, ReportError> {
            let error = ReportError::WriteReport;
            let temp = c"report.tmp";
            let report = c"report.md";
            if !self.still_visible().map_err(|_| error)? {
                return Err(error);
            }
            self.write_new("report.tmp", bytes).map_err(|_| error)?;
            let fd = self.handle.as_raw_fd();
            // Both names are fixed, NUL-terminated and resolved in the pinned private directory.
            let result = unsafe {
                libc::syscall(
                    libc::SYS_renameat2,
                    fd,
                    temp.as_ptr(),
                    fd,
                    report.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            };
            if result != 0 {
                let _ = fs::remove_file(child(&self.handle, "report.tmp"));
                return Err(error);
            }
            if !self.still_visible().map_err(|_| error)? {
                return Err(error);
            }
            Ok(self
                .root
                .join(".matato-testing/results/runs")
                .join(&self.id)
                .join("report.md"))
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod storage {
    use super::ReportError;
    use std::{
        io,
        path::{Path, PathBuf},
    };

    pub(super) struct RunDir;
    impl RunDir {
        pub(super) fn open(_: &Path, _: &str) -> Result<Self, ReportError> {
            Err(ReportError::UnsupportedPlatform)
        }
        pub(super) fn attachment(&mut self, _: &str, _: &[u8]) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
        pub(super) fn completed(&self, _: &str) -> bool {
            false
        }
        pub(super) fn commit(self, _: &[u8]) -> Result<PathBuf, ReportError> {
            Err(ReportError::UnsupportedPlatform)
        }
    }
}
