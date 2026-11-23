//! Native replay for explicitly provisioned, disposable loopback fixtures.
use crate::{
    contract::{
        Cleanup,
        browser::{
            Action, BrowserBinding, BrowserScenario, BrowserSuite, Selector, Step, relative_url,
        },
    },
    evidence::{
        Artifact, BrowserAction, Diagnostic, Evidence, MissingReason, Phase, SafeLabel,
        SafeScenarioResult, SafeValue, StepEvidence, StepKey, StepPayload, StepStatus,
        SuiteOutcome,
    },
    runtime,
};
use playwright_rs::{
    Browser, BrowserContextOptions, ClickOptions, FillOptions, GetByRoleOptions, GotoOptions,
    LaunchOptions, Page, Playwright, ScreenshotOptions,
    protocol::{FulfillOptions, ProxySettings, Viewport},
    server::{
        channel_owner::ChannelOwner,
        connection::{Connection, ConnectionExt, ConnectionLike},
        transport::PipeTransport,
    },
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    future::Future,
    io::Read,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};
use ureq::{Agent, http::Request};
use url::Url;

const IO_BOUND: Duration = Duration::from_secs(5);
const LAUNCH_BOUND: Duration = Duration::from_secs(15);
const DRIVER_VERSION: &str = "1.65.1";
const CHROMIUM_VERSION: &str = "159.0.8154.6";
const PROOF_LIMIT: u64 = 4096;
const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;
const REQUEST_LIMIT: usize = 64;

/// Trusted caller configuration only. Never derive these paths from a suite.
pub struct Provision<'a> {
    /// Absolute path to the driver bundle containing `node` and `package/cli.js`.
    pub driver_dir: &'a Path,
    /// Absolute path to the compatible local Chromium executable.
    pub chromium: &'a Path,
    /// Exact origin-relative URLs reviewed for synthetic screenshot content. Empty disables capture.
    pub screenshot_paths: &'a [&'a str],
}

/// Call from synchronous execution after verifying approval and resolving the exact binding.
/// `scenario_id` selects one scenario; `None` replays the saved order.
pub fn run(
    suite: &BrowserSuite,
    binding: &BrowserBinding,
    scenario_id: Option<&str>,
    provision: Option<&Provision<'_>>,
    evidence: &mut Evidence,
) -> SuiteOutcome {
    let mut scenarios = Vec::new();
    let mut cleanup = Cleanup::NotRequired;
    let valid_binding =
        suite.resolve_binding(Some(binding.origin().as_str()), Some(binding.fixture())).is_ok();
    let unavailable =
        if valid_binding { Diagnostic::PlatformUnavailable } else { Diagnostic::BindingMismatch };
    let platform = provision
        .filter(|_| valid_binding && cfg!(target_os = "linux") && loopback(binding.origin()))
        .and_then(|p| {
            Some((
                p,
                checked_files(p)?,
                tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?,
            ))
        });
    for scenario in suite.scenarios.iter().filter(|s| scenario_id.is_none_or(|id| s.id == id)) {
        let replay = Replay { suite, binding, scenario };
        if runtime::is_cancelled() {
            scenarios.push(replay.unstarted(evidence, None));
        } else if let Some((p, files, rt)) = &platform {
            let (result, stopped) =
                tracing::dispatcher::with_default(&tracing::Dispatch::none(), || {
                    rt.block_on(replay.run(p, files, evidence))
                });
            if stopped == Cleanup::Failed || cleanup == Cleanup::NotRequired {
                cleanup = stopped;
            }
            scenarios.push(result);
        } else {
            scenarios.push(replay.unstarted(evidence, Some(unavailable)));
        }
    }
    let diagnostic = if cleanup == Cleanup::Failed {
        Some(Diagnostic::CleanupFailed)
    } else if runtime::is_cancelled() {
        Some(Diagnostic::Cancelled)
    } else if platform.is_none() || scenarios.is_empty() {
        Some(unavailable)
    } else {
        None
    };
    SuiteOutcome { scenarios, cleanup, diagnostic }
}

struct Files {
    node: PathBuf,
    cli: PathBuf,
    chromium: String,
}

fn checked_files(p: &Provision<'_>) -> Option<Files> {
    #[derive(Deserialize)]
    struct Package {
        name: String,
        version: String,
    }
    let file = |path: &Path| {
        let path = path.is_absolute().then(|| path.canonicalize().ok()).flatten()?;
        path.is_file().then_some(path)
    };
    let node = file(&p.driver_dir.join("node"))?;
    let cli = file(&p.driver_dir.join("package/cli.js"))?;
    let metadata = file(&p.driver_dir.join("package/package.json"))?;
    let mut bytes = Vec::new();
    std::fs::File::open(metadata).ok()?.take(64 * 1024).read_to_end(&mut bytes).ok()?;
    let pkg: Package = serde_json::from_slice(&bytes).ok()?;
    if pkg.name != "playwright-core" || pkg.version != DRIVER_VERSION {
        return None;
    }
    Some(Files { node, cli, chromium: file(p.chromium)?.to_str()?.into() })
}

fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    }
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

fn prove(suite: &BrowserSuite, binding: &BrowserBinding) -> bool {
    let Some(target) = relative_url(binding.origin(), &suite.fixture_check_path) else {
        return false;
    };
    let Ok(mut response) = agent().get(target.as_str()).call() else {
        return false;
    };
    if response.status() != 200 {
        return false;
    }
    let Ok(body) = response.body_mut().with_config().limit(PROOF_LIMIT).read_to_vec() else {
        return false;
    };
    serde_json::from_slice::<FixtureProof>(&body).is_ok_and(|proof| {
        proof.fixture == binding.fixture() && proof.state == "empty" && proof.synthetic
    })
}

struct Replay<'a> {
    suite: &'a BrowserSuite,
    binding: &'a BrowserBinding,
    scenario: &'a BrowserScenario,
}

impl Replay<'_> {
    async fn run(
        &self,
        provision: &Provision<'_>,
        files: &Files,
        evidence: &mut Evidence,
    ) -> (SafeScenarioResult, Cleanup) {
        let start = Instant::now();
        let issue = (!prove(self.suite, self.binding)).then_some(Diagnostic::FixtureUnavailable);
        self.record(evidence, "fixture-proof", Phase::Setup, start, issue);
        let issue = issue.or_else(|| runtime::is_cancelled().then_some(Diagnostic::Cancelled));
        if issue.is_some() {
            return (self.unstarted(evidence, issue), Cleanup::NotRequired);
        }

        let start = Instant::now();
        let Ok((private, sink, proxy, process)) = local_process(files) else {
            let issue = Some(Diagnostic::PlatformUnavailable);
            self.record(evidence, "browser-setup", Phase::Setup, start, issue);
            return (self.unstarted(evidence, issue), Cleanup::NotRequired);
        };
        let browser = process.launch(files, &proxy).await;
        let supported = browser.as_ref().filter(|b| b.version() == CHROMIUM_VERSION);
        let issue = supported.is_none().then_some(Diagnostic::PlatformUnavailable);
        self.record(evidence, "browser-setup", Phase::Setup, start, issue);
        let (mut result, context_ok) = match supported {
            Some(browser) => self.with_context(browser, provision, evidence).await,
            None => (self.unstarted(evidence, issue), true),
        };
        let start = Instant::now();
        let browser_ok = match browser {
            Some(b) => closed(b.close()).await,
            None => true,
        };
        let driver_ok = process.finish().await;
        drop(sink);
        let clean = private.close().is_ok() && context_ok && browser_ok && driver_ok;
        let issue = (!clean).then_some(Diagnostic::CleanupFailed);
        self.record(evidence, "browser-cleanup", Phase::Cleanup, start, issue);
        if let Some(issue) = issue {
            result.status = StepStatus::Blocked;
            result.detail = result.detail.or(Some(SafeValue::Diagnostic(issue)));
        }
        (result, if clean { Cleanup::Passed } else { Cleanup::Failed })
    }
}

fn local_process(
    files: &Files,
) -> std::io::Result<(tempfile::TempDir, TcpListener, String, Driver)> {
    let private = tempfile::tempdir_in("/tmp")?;
    // Hold the port without forwarding: any traffic that evades routing cannot reach the target.
    let sink = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let proxy = format!("http://{}", sink.local_addr()?);
    let process = Driver::spawn(files, private.path())?;
    Ok((private, sink, proxy, process))
}

async fn closed(work: impl Future<Output = playwright_rs::Result<()>>) -> bool {
    timeout(IO_BOUND, work).await.is_ok_and(|r| r.is_ok())
}

struct Driver {
    process: tokio::process::Child,
    connection: Arc<Connection>,
}

impl Driver {
    fn spawn(files: &Files, private: &Path) -> std::io::Result<Self> {
        let mut command = Command::new(&files.node);
        command
            .arg(&files.cli)
            .arg("run-driver")
            .env_clear()
            .current_dir(private)
            .env("HOME", private)
            .env("TMPDIR", private)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut process = command.spawn()?;
        let (transport, rx) =
            PipeTransport::new(process.stdin.take().unwrap(), process.stdout.take().unwrap());
        let (writer, reader) = transport.into_parts();
        let connection = Arc::new(Connection::new(writer, reader, rx));
        let background = Arc::clone(&connection);
        tokio::spawn(async move {
            background.run().await;
        });
        Ok(Self { process, connection })
    }

    async fn launch(&self, files: &Files, proxy: &str) -> Option<Browser> {
        timeout(LAUNCH_BOUND, async {
            let object = self.connection.initialize_playwright().await?;
            let pw: Playwright = self.connection.get_typed(object.guid()).await?;
            let options = LaunchOptions::new()
                .executable_path(files.chromium.clone())
                .headless(true)
                .chromium_sandbox(true)
                .timeout(IO_BOUND.as_millis() as f64)
                .handle_sigint(false)
                .handle_sigterm(false)
                .handle_sighup(false)
                .args(vec![
                    "--disable-quic".into(),
                    "--no-pings".into(),
                    "--disable-external-intent-requests".into(),
                ])
                .proxy(ProxySettings::new(proxy).bypass("<-loopback>"));
            pw.chromium().launch_with_options(options).await
        })
        .await
        .ok()?
        .ok()
    }

    async fn finish(mut self) -> bool {
        self.connection.close_writer();
        if let Ok(wait) = timeout(IO_BOUND, self.process.wait()).await {
            return wait.is_ok_and(|status| status.success());
        }
        let _ = self.process.start_kill();
        let _ = timeout(IO_BOUND, self.process.wait()).await;
        false
    }
}

impl Replay<'_> {
    async fn with_context(
        &self,
        browser: &Browser,
        provision: &Provision<'_>,
        evidence: &mut Evidence,
    ) -> (SafeScenarioResult, bool) {
        let options = BrowserContextOptions::builder()
            .viewport(Viewport { width: 800, height: 600 })
            .device_scale_factor(1.0)
            .ignore_https_errors(false)
            .accept_downloads(false)
            .javascript_enabled(false)
            .service_workers("block".into())
            .build();
        let Ok(Ok(context)) = timeout(IO_BOUND, browser.new_context_with_options(options)).await
        else {
            return (self.unstarted(evidence, Some(Diagnostic::SetupFailed)), false);
        };
        let violated = Arc::new(AtomicBool::new(false));
        let page = timeout(IO_BOUND, async {
            let page = context.new_page().await?;
            let popup = violated.clone();
            context
                .on_page(move |unexpected| {
                    let popup = popup.clone();
                    async move {
                        popup.store(true, Ordering::Release);
                        let _ = unexpected.close().await;
                        Ok(())
                    }
                })
                .await?;
            let gateway = Gateway {
                origin: self.binding.origin().clone(),
                frame: page.main_frame().await?.guid().into(),
                violated: violated.clone(),
                requests: Arc::default(),
            };
            context
                .route("**/*", move |route| {
                    let gateway = gateway.clone();
                    async move { gateway.handle(route).await }
                })
                .await?;
            Ok::<_, playwright_rs::Error>(page)
        })
        .await;
        let mut result = match page {
            Ok(Ok(page)) => self.steps(&page, provision, &violated, evidence).await,
            _ => self.unstarted(evidence, Some(Diagnostic::SetupFailed)),
        };
        let closed = closed(context.close()).await;
        if violated.load(Ordering::Acquire) {
            result.status = StepStatus::Blocked;
            result.detail =
                result.detail.or(Some(SafeValue::Diagnostic(Diagnostic::TransportFailed)));
        }
        (result, closed)
    }
}

#[derive(Clone)]
struct Gateway {
    origin: Url,
    frame: String,
    violated: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
}

impl Gateway {
    async fn handle(&self, route: playwright_rs::Route) -> playwright_rs::Result<()> {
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
    let content_type = response.headers().get("content-type")?.to_str().ok()?.to_owned();
    let body = response.body_mut().with_config().limit(RESPONSE_LIMIT).read_to_vec().ok()?;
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

fn safe_page_url(origin: &Url, candidate: &str) -> Option<Url> {
    let url = Url::parse(candidate).ok()?;
    (url.scheme() == origin.scheme()
        && url.origin() == origin.origin()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

type Issue = (StepStatus, Diagnostic);
const MISMATCH: Issue = (StepStatus::Fail, Diagnostic::AssertionMismatch);
const TRANSPORT: Issue = (StepStatus::Blocked, Diagnostic::TransportFailed);
const CANCELLED: Issue = (StepStatus::Blocked, Diagnostic::Cancelled);

impl Replay<'_> {
    async fn steps(
        &self,
        page: &Page,
        provision: &Provision<'_>,
        violated: &AtomicBool,
        evidence: &mut Evidence,
    ) -> SafeScenarioResult {
        let origin = self.binding.origin();
        let start = Instant::now();
        let mut result = self.summary(StepStatus::Pass, None);
        for step in &self.scenario.steps {
            let key = self.key(&step.id);
            if result.status != StepStatus::Pass || runtime::is_cancelled() {
                evidence.record(StepEvidence::not_run(key, Phase::Replay));
                if result.status == StepStatus::Pass {
                    result = self.summary(StepStatus::Blocked, Some(Diagnostic::Cancelled));
                }
                continue;
            }
            let start = Instant::now();
            let mut outcome = bounded(step, action(page, origin, step)).await;
            let elapsed = start.elapsed();
            if page.is_closed()
                || violated.load(Ordering::Acquire)
                || !(page.url() == "about:blank" || safe_page_url(origin, &page.url()).is_some())
            {
                outcome = Err(TRANSPORT);
            }
            let screenshot = capture(page, origin, provision, violated, &key, evidence).await;
            let (status, detail) = match outcome {
                Ok(()) => (StepStatus::Pass, None),
                Err((status, why)) => {
                    result = self.summary(status, Some(why));
                    result.failing_step = Some(key.step_id.clone());
                    (status, result.detail)
                }
            };
            let mismatch = status == StepStatus::Fail;
            let expected = mismatch.then_some(SafeValue::Redacted);
            let actual = mismatch.then_some(SafeValue::Redacted);
            if mismatch {
                result.expected = expected;
                result.actual = actual;
            }
            evidence.record(StepEvidence {
                key,
                phase: Phase::Replay,
                elapsed: Some(elapsed),
                status,
                detail,
                expected,
                actual,
                payload: StepPayload::Browser { action: evidence_action(&step.action), screenshot },
            });
        }
        result.elapsed = Some(start.elapsed());
        result
    }
}

async fn bounded(step: &Step, work: impl Future<Output = Result<(), Issue>>) -> Result<(), Issue> {
    tokio::select! {
        result = timeout(Duration::from_millis(step.timeout_ms), work) => result.unwrap_or(Err(TRANSPORT)),
        () = cancelled() => Err(CANCELLED),
    }
}

async fn cancelled() {
    while !runtime::is_cancelled() {
        sleep(Duration::from_millis(25)).await;
    }
}

async fn action(page: &Page, origin: &Url, step: &Step) -> Result<(), Issue> {
    let bound = step.timeout_ms as f64;
    let selector = match &step.action {
        Action::Navigate { path } => {
            let url = relative_url(origin, path).ok_or(TRANSPORT)?;
            let options = GotoOptions::new().timeout(Duration::from_millis(step.timeout_ms));
            page.goto(url.as_str(), Some(options)).await.map_err(|_| TRANSPORT)?;
            return Ok(());
        }
        Action::AssertUrl { path } => {
            return assertion(relative_url(origin, path) == safe_page_url(origin, &page.url()));
        }
        Action::Click { selector }
        | Action::Fill { selector, .. }
        | Action::AssertVisible { selector }
        | Action::AssertText { selector, .. } => selector,
    };
    let locator = match selector {
        Selector::TestId { test_id } => page.get_by_test_id(test_id),
        Selector::Role { role, name } => page
            .get_by_role((*role).into(), Some(GetByRoleOptions::default().name(name).exact(true))),
    };
    let count = locator.count().await.map_err(|_| TRANSPORT)?;
    let is_assertion =
        matches!(step.action, Action::AssertVisible { .. } | Action::AssertText { .. });
    if count != 1 {
        return Err(if is_assertion {
            MISMATCH
        } else {
            (StepStatus::Blocked, Diagnostic::PreconditionFailed)
        });
    }
    match &step.action {
        Action::Fill { value, .. } => locator
            .fill(value, Some(FillOptions::builder().timeout(bound).build()))
            .await
            .map_err(|_| TRANSPORT),
        Action::Click { .. } => locator
            .click(Some(ClickOptions::builder().timeout(bound).build()))
            .await
            .map_err(|_| TRANSPORT),
        Action::AssertVisible { .. } => {
            assertion(locator.is_visible().await.map_err(|_| TRANSPORT)?)
        }
        Action::AssertText { text, .. } => {
            assertion(locator.text_content().await.map_err(|_| TRANSPORT)?.as_deref() == Some(text))
        }
        _ => unreachable!(),
    }
}

fn assertion(matched: bool) -> Result<(), Issue> {
    matched.then_some(()).ok_or(MISMATCH)
}

async fn capture(
    page: &Page,
    origin: &Url,
    provision: &Provision<'_>,
    violated: &AtomicBool,
    key: &StepKey,
    evidence: &mut Evidence,
) -> Artifact {
    let reviewed = || {
        safe_page_url(origin, &page.url()).is_some_and(|url| {
            !violated.load(Ordering::Acquire)
                && provision
                    .screenshot_paths
                    .iter()
                    .any(|path| relative_url(origin, path).as_ref() == Some(&url))
        })
    };
    if runtime::is_cancelled() {
        return Artifact::Missing(MissingReason::NotAttempted);
    }
    if !reviewed() {
        return Artifact::Missing(MissingReason::UnsafeContent);
    }
    let options = ScreenshotOptions::builder()
        .timeout(IO_BOUND.as_millis() as f64)
        .mask(vec![page.locator("input, textarea, select, [data-sensitive], [contenteditable]")])
        .build();
    match timeout(IO_BOUND, page.screenshot(options)).await {
        Ok(Ok(png)) if reviewed() => evidence.screenshot(key, &png),
        Ok(Ok(_)) => Artifact::Missing(MissingReason::UnsafeContent),
        _ => Artifact::Missing(MissingReason::CaptureFailed),
    }
}

fn evidence_action(action: &Action) -> BrowserAction {
    match action {
        Action::Navigate { .. } => BrowserAction::Navigate,
        Action::Fill { .. } => BrowserAction::Fill,
        Action::Click { .. } => BrowserAction::Click,
        Action::AssertVisible { .. } => BrowserAction::AssertVisible,
        Action::AssertText { .. } => BrowserAction::AssertText,
        Action::AssertUrl { .. } => BrowserAction::AssertUrl,
    }
}

impl Replay<'_> {
    fn key(&self, id: &str) -> StepKey {
        StepKey::new(&self.suite.id, &self.scenario.id, id)
    }

    fn summary(&self, status: StepStatus, issue: Option<Diagnostic>) -> SafeScenarioResult {
        SafeScenarioResult {
            id: SafeLabel::id(&self.scenario.id),
            status,
            elapsed: None,
            detail: issue.map(SafeValue::Diagnostic),
            failing_step: None,
            expected: None,
            actual: None,
        }
    }

    fn unstarted(&self, evidence: &mut Evidence, issue: Option<Diagnostic>) -> SafeScenarioResult {
        for step in &self.scenario.steps {
            evidence.record(StepEvidence::not_run(self.key(&step.id), Phase::Replay));
        }
        self.summary(if issue.is_some() { StepStatus::Blocked } else { StepStatus::NotRun }, issue)
    }

    fn record(
        &self,
        evidence: &mut Evidence,
        id: &str,
        phase: Phase,
        start: Instant,
        issue: Option<Diagnostic>,
    ) {
        evidence.record(StepEvidence {
            key: self.key(id),
            phase,
            elapsed: Some(start.elapsed()),
            status: if issue.is_none() { StepStatus::Pass } else { StepStatus::Blocked },
            detail: issue.map(SafeValue::Diagnostic),
            expected: None,
            actual: None,
            payload: StepPayload::None(MissingReason::NotApplicable),
        });
    }
}
