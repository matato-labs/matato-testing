use super::{
    Replay,
    network::{Gateway, Traffic},
    target::Destination,
};
use crate::{
    browser_replay::{
        CANCELLED, IO_BOUND, Issue, MISMATCH, TRANSPORT, cancelled, capture, closed,
        gateway::safe_page_url,
    },
    contract::{
        browser::{Selector, relative_url},
        interactive::{Action, Step},
    },
    evidence::{
        Artifact, BrowserAction, Diagnostic, Evidence, MissingReason, Phase, SafeScenarioResult,
        SafeValue, StepEvidence, StepKey, StepPayload, StepStatus,
    },
};
use playwright_rs::{
    Browser, BrowserContext, BrowserContextOptions, ClickOptions, GetByRoleOptions, GotoOptions,
    Locator, Page,
    protocol::{CheckOptions, FillOptions, SelectOptions},
    server::channel_owner::ChannelOwner,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

pub(super) struct Session {
    target: Arc<Destination>,
    run_id: Option<String>,
    screenshots: bool,
    traffic: Arc<Traffic>,
    context: Option<BrowserContext>,
    page: Option<Page>,
    active: Arc<AtomicBool>,
    closed_all: bool,
}

impl Session {
    pub fn new(target: Arc<Destination>, run_id: Option<&str>) -> Self {
        let screenshots = run_id.is_some()
            || std::env::var_os("MATATO_BROWSER_SCREENSHOTS").is_some_and(|value| value == "1");
        Self {
            target,
            run_id: run_id.map(str::to_owned),
            screenshots,
            traffic: Arc::default(),
            context: None,
            page: None,
            active: Arc::default(),
            closed_all: true,
        }
    }

    pub fn issue(&self) -> Option<Diagnostic> {
        self.traffic.issue()
    }

    pub async fn close(&mut self) -> bool {
        self.active.store(false, Relaxed);
        self.page = None;
        if let Some(context) = self.context.as_ref() {
            self.closed_all &= closed(context.close()).await;
            self.context = None;
        }
        self.closed_all
    }

    async fn open(&mut self, browser: &Browser) -> playwright_rs::Result<()> {
        let options = BrowserContextOptions::builder()
            .accept_downloads(false)
            .javascript_enabled(true)
            .service_workers("block".into())
            .build();
        self.context = Some(browser.new_context_with_options(options).await?);
        let context = self.context.as_ref().unwrap();
        let page = context.new_page().await?;
        self.active = Arc::new(AtomicBool::new(true));
        let traffic = self.traffic.clone();
        let denial = self.target.denial();
        context
            .on_page(move |popup| {
                traffic.mark(denial);
                async move { popup.close().await }
            })
            .await?;
        let traffic = self.traffic.clone();
        let target = self.target.clone();
        let active = self.active.clone();
        context
            .route_web_socket("**/*", move |socket| {
                // No upstream WebSocket is ever opened, even for an optional channel.
                if active.load(Relaxed)
                    && !(traffic.charge(target.request_limit())
                        && target.closes_offline(socket.url()))
                {
                    traffic.mark(target.denial());
                }
                async move { socket.close(None).await }
            })
            .await?;
        let gateway = Arc::new(Gateway {
            target: self.target.clone(),
            traffic: self.traffic.clone(),
            frame: page.main_frame().await?.guid().into(),
            run_id: self.run_id.clone(),
            active: self.active.clone(),
        });
        context
            .route("**/*", move |route| {
                let gateway = gateway.clone();
                async move { gateway.handle(route).await }
            })
            .await?;
        self.page = Some(page);
        Ok(())
    }

    pub async fn steps(
        &mut self,
        browser: &Browser,
        replay: &Replay<'_>,
        evidence: &mut Evidence,
    ) -> SafeScenarioResult {
        let start = Instant::now();
        let mut result = replay.summary(StepStatus::Pass, None);
        for step in &replay.scenario.steps {
            let key = replay.key(&step.id);
            if result.status != StepStatus::Pass {
                evidence.record(StepEvidence::not_run(key, Phase::Replay));
                continue;
            }
            let start = Instant::now();
            let outcome = self.step(browser, step).await;
            let elapsed = start.elapsed();
            if let Err((status, issue)) = outcome {
                self.active.store(false, Relaxed);
                result = replay.summary(status, Some(issue));
                result.failing_step = Some(key.step_id.clone());
                if status == StepStatus::Fail {
                    result.expected = Some(SafeValue::Redacted);
                    result.actual = Some(SafeValue::Redacted);
                }
            }
            let screenshot = self.screenshot(replay, &key, evidence).await;
            evidence.record(StepEvidence {
                key,
                phase: Phase::Replay,
                elapsed: Some(elapsed),
                status: result.status,
                detail: result.detail,
                expected: result.expected,
                actual: result.actual,
                payload: StepPayload::Browser {
                    action: action_label(&step.action),
                    screenshot,
                },
            });
        }
        result.elapsed = Some(start.elapsed());
        result
    }

    async fn screenshot(
        &self,
        replay: &Replay<'_>,
        key: &StepKey,
        evidence: &mut Evidence,
    ) -> Artifact {
        if !self.screenshots {
            return Artifact::Missing(MissingReason::NotApplicable);
        }
        let Some(page) = &self.page else {
            return Artifact::Missing(MissingReason::NotAttempted);
        };
        let origin = self.target.origin();
        let reviewed = || {
            self.issue().is_none()
                && safe_page_url(origin, &page.url()).is_some_and(|url| {
                    self.target.allows_read(&url)
                        && replay.scenario.steps.iter().any(|step| match &step.action {
                            Action::Navigate { path }
                            | Action::FreshContext { path }
                            | Action::AssertUrl { path } => {
                                relative_url(origin, path).as_ref() == Some(&url)
                            }
                            _ => false,
                        })
                })
        };
        capture(page, reviewed, key, evidence).await
    }

    async fn step(&mut self, browser: &Browser, step: &Step) -> Result<(), Issue> {
        let bound = Duration::from_millis(step.timeout_ms);
        let overhead = if matches!(
            step.action,
            Action::Navigate { .. } | Action::FreshContext { .. }
        ) {
            IO_BOUND
        } else {
            Duration::ZERO
        };
        self.traffic.set_bound(bound + overhead);
        let traffic = self.traffic.clone();
        let result = tokio::select! {
            biased;
            () = cancelled() => Err(CANCELLED),
            issue = blocked(&traffic) => Err((StepStatus::Blocked, issue)),
            result = timeout(bound + overhead + Duration::from_millis(100), self.perform(browser, step, bound)) => result.unwrap_or(Err(TRANSPORT)),
        };
        if let Some(issue) = self.issue() {
            return Err((StepStatus::Blocked, issue));
        }
        if result != Err(CANCELLED)
            && (!browser.is_connected() || self.page.as_ref().is_some_and(Page::is_closed))
        {
            return Err(TRANSPORT);
        }
        if !matches!(result, Ok(()) | Err(MISMATCH)) {
            return result;
        }
        let page = self.page.as_ref().ok_or(TRANSPORT)?;
        let denial = (StepStatus::Blocked, self.target.denial());
        let url = safe_page_url(self.target.origin(), &page.url()).ok_or(denial)?;
        if !self.target.allows_read(&url) {
            return Err(denial);
        }
        result
    }

    async fn perform(
        &mut self,
        browser: &Browser,
        step: &Step,
        bound: Duration,
    ) -> Result<(), Issue> {
        let action = &step.action;
        if matches!(action, Action::FreshContext { .. }) && !self.close().await {
            return Err((StepStatus::Blocked, Diagnostic::CleanupFailed));
        }
        if self.page.is_none() {
            timeout(IO_BOUND, self.open(browser))
                .await
                .map_err(|_| TRANSPORT)?
                .map_err(|_| (StepStatus::Blocked, Diagnostic::SetupFailed))?;
        }
        let page = self.page.as_ref().ok_or(TRANSPORT)?;
        let options = GotoOptions::new().timeout(bound);
        match action {
            Action::Navigate { path } | Action::FreshContext { path } => {
                let url = relative_url(self.target.origin(), path).ok_or(TRANSPORT)?;
                page.goto(url.as_str(), Some(options))
                    .await
                    .map_err(|_| TRANSPORT)?;
                Ok(())
            }
            Action::Reload => page
                .reload(Some(options))
                .await
                .map(|_| ())
                .map_err(|_| TRANSPORT),
            Action::Click { .. }
            | Action::Fill { .. }
            | Action::Select { .. }
            | Action::Check { .. }
            | Action::Uncheck { .. } => interact(page, action, bound).await,
            _ => assertion(page, &self.target, action, bound).await,
        }
    }
}

async fn blocked(traffic: &Traffic) -> Diagnostic {
    loop {
        if let Some(issue) = traffic.issue() {
            return issue;
        }
        sleep(Duration::from_millis(25)).await;
    }
}

fn locator(page: &Page, action: &Action) -> Option<Locator> {
    Some(match action.selector()? {
        Selector::TestId { test_id } => page.get_by_test_id(test_id),
        Selector::Role { role, name } => page.get_by_role(
            (*role).into(),
            Some(GetByRoleOptions::default().name(name).exact(true)),
        ),
    })
}

async fn interact(page: &Page, action: &Action, bound: Duration) -> Result<(), Issue> {
    let target = locator(page, action).ok_or(TRANSPORT)?;
    let ms = bound.as_millis() as f64;
    // Each operation is sent once. Playwright may wait for actionability before dispatch.
    match action {
        Action::Click { .. } => {
            target
                .click(Some(ClickOptions::builder().timeout(ms).build()))
                .await
        }
        Action::Fill { value, .. } => {
            target
                .fill(value, Some(FillOptions::builder().timeout(ms).build()))
                .await
        }
        Action::Select { value, .. } => target
            .select_option(
                value.as_str(),
                Some(SelectOptions::builder().timeout(ms).build()),
            )
            .await
            .map(|_| ()),
        Action::Check { .. } => {
            target
                .check(Some(CheckOptions::builder().timeout(ms).build()))
                .await
        }
        Action::Uncheck { .. } => {
            target
                .uncheck(Some(CheckOptions::builder().timeout(ms).build()))
                .await
        }
        _ => unreachable!(),
    }
    .map_err(|_| (StepStatus::Blocked, Diagnostic::InteractionFailed))
}

async fn assertion(
    page: &Page,
    target: &Destination,
    action: &Action,
    bound: Duration,
) -> Result<(), Issue> {
    let deadline = Instant::now() + bound;
    let selector = locator(page, action);
    loop {
        if page.is_closed() {
            return Err(TRANSPORT);
        }
        let matched = if let Action::AssertUrl { path } = action {
            relative_url(target.origin(), path) == safe_page_url(target.origin(), &page.url())
        } else {
            matched(selector.as_ref().ok_or(TRANSPORT)?, action)
                .await
                .map_err(|_| TRANSPORT)?
        };
        if matched {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(MISMATCH);
        }
        sleep(remaining.min(Duration::from_millis(50))).await;
    }
}

async fn matched(locator: &Locator, action: &Action) -> playwright_rs::Result<bool> {
    let count = locator.count().await?;
    if matches!(action, Action::AssertAbsent { .. }) {
        return Ok(count == 0);
    }
    if count != 1 {
        return Ok(false);
    }
    match action {
        Action::AssertVisible { .. } => locator.is_visible().await,
        Action::AssertText { text, .. } => {
            Ok(locator.text_content().await?.as_deref() == Some(text))
        }
        Action::AssertValue { value, .. } => match locator.input_value(None).await {
            Ok(actual) => Ok(&actual == value),
            // The pinned driver reports a non-control match as a protocol error.
            // Keep polling only for this exact diagnostic, not for driver failures.
            Err(playwright_rs::Error::ProtocolError(message))
                if message.lines().next().map(str::trim_end)
                    == Some("Error: Node is not an <input>, <textarea> or <select> element") =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        },
        _ => unreachable!(),
    }
}

fn action_label(action: &Action) -> BrowserAction {
    match action {
        Action::Navigate { .. } => BrowserAction::Navigate,
        Action::FreshContext { .. } => BrowserAction::FreshContext,
        Action::Reload => BrowserAction::Reload,
        Action::Click { .. } => BrowserAction::Click,
        Action::Fill { .. } => BrowserAction::Fill,
        Action::Select { .. } => BrowserAction::Select,
        Action::Check { .. } => BrowserAction::Check,
        Action::Uncheck { .. } => BrowserAction::Uncheck,
        Action::AssertVisible { .. } => BrowserAction::AssertVisible,
        Action::AssertAbsent { .. } => BrowserAction::AssertAbsent,
        Action::AssertText { .. } => BrowserAction::AssertText,
        Action::AssertValue { .. } => BrowserAction::AssertValue,
        Action::AssertUrl { .. } => BrowserAction::AssertUrl,
    }
}
