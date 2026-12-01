//! Current local results, independent of the tracked suite and baseline.

use crate::{
    baseline,
    contract::Cleanup,
    evidence::{SafeScenarioResult, StepStatus},
    local_files::{LIMIT, read, write_new},
    report::{RunSummary, SuiteRow},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub(crate) const STATUS_FILE: &str = ".matato-testing/results/status.json";
const FILE: &str = "status.json";

pub(crate) type Bindings = BTreeMap<String, (String, String)>;
pub(crate) type SelectedScenarios = BTreeMap<String, String>;

#[derive(Deserialize, Serialize)]
pub(crate) struct Current {
    version: u8,
    last_run: Observation,
    #[serde(default)]
    suites: BTreeMap<String, Suite>,
    #[serde(default)]
    candidates: BTreeMap<String, Observation>,
}

#[derive(Default, Deserialize, Serialize)]
struct Suite {
    baseline: Option<String>,
    latest: Observation,
    scenarios: BTreeMap<String, Scenario>,
}

#[derive(Default, Deserialize, Serialize)]
struct Scenario {
    latest: Observation,
    #[serde(skip_serializing_if = "Option::is_none")]
    regression: Option<Observation>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Observation {
    status: String,
    commit: Option<String>,
    clean: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failing_step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_match: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cleanup: Option<Cleanup>,
}

impl Observation {
    fn new(run: &RunSummary, status: StepStatus, diagnostic: Option<String>) -> Self {
        let revision = run.start_revision.as_ref();
        Self {
            status: crate::report::status(status).into(),
            commit: revision.and_then(|r| r.commit().map(str::to_owned)),
            clean: revision.map(|r| r.clean),
            diagnostic,
            ..Self::default()
        }
    }

    fn suite(run: &RunSummary, row: &SuiteRow) -> Option<Self> {
        let mut observation = Self::new(
            run,
            row.verdict?.into(),
            row.diagnostic.map(|d| d.to_string()),
        );
        observation.cleanup = Some(row.cleanup);
        Some(observation)
    }
}

impl Current {
    pub(crate) fn update(
        &mut self,
        root: &Path,
        run: &RunSummary,
        bindings: &Bindings,
        selected: &SelectedScenarios,
    ) {
        self.record_run(run);
        self.refresh_baselines(root);
        for row in &run.suites {
            let Some(mut latest) = Observation::suite(run, row) else {
                continue;
            };
            let id = row.id.as_str();
            latest.selection = selected.get(id).cloned();
            let active = baseline::active(root, id);
            let matching = active
                .as_ref()
                .map(|(_, baseline)| baseline)
                .filter(|baseline| {
                    bindings.get(id).is_some_and(|(manifest, target)| {
                        baseline.manifest_sha256 == *manifest && baseline.binding_sha256 == *target
                    })
                });
            let suite = self.suites.entry(id.into()).or_default();
            suite.baseline = active.as_ref().map(|(key, _)| key.clone());
            suite.latest = latest;
            for result in &row.scenarios {
                let comparable = matching.is_some_and(|baseline| {
                    baseline.scenarios.iter().any(|id| id == result.id.as_str())
                });
                suite.update_scenario(run, result, comparable);
            }
            if row.scenarios.is_empty()
                && let Some(scenario) = selected.get(id)
            {
                suite.scenarios.entry(scenario.clone()).or_default().latest = suite.latest.clone();
            }
        }
    }

    pub(crate) fn record_candidate(&mut self, root: &Path, id: &str, run: &RunSummary) {
        self.record_run(run);
        self.refresh_baselines(root);
        // An unpublished candidate's result never replaces the saved suite's status.
        let result = run
            .suites
            .first()
            .and_then(|row| Observation::suite(run, row));
        let mut observation = result.unwrap_or_else(|| self.last_run.clone());
        if let Some(scenario) = run
            .suites
            .iter()
            .flat_map(|row| &row.scenarios)
            .find(|scenario| matches!(scenario.status, StepStatus::Fail | StepStatus::Blocked))
        {
            observation.failing_step = scenario.failing_step.as_ref().map(|id| id.as_str().into());
            observation.diagnostic = observation
                .diagnostic
                .or_else(|| scenario.detail.map(|detail| detail.to_string()));
        }
        if let Some(error) = run.runner_error.or(run.diagnostic) {
            observation.diagnostic = Some(error.to_string());
        }
        self.candidates.insert(id.into(), observation);
    }

    fn record_run(&mut self, run: &RunSummary) {
        self.last_run = Observation::new(
            run,
            run.verdict.into(),
            run.runner_error.or(run.diagnostic).map(|d| d.to_string()),
        );
        self.last_run.selection = Some(run.selector.as_str().into());
    }

    fn refresh_baselines(&mut self, root: &Path) {
        self.suites
            .retain(|id, suite| baseline::active(root, id).map(|(key, _)| key) == suite.baseline);
    }

    pub(crate) fn regressions(&self) -> impl Iterator<Item = (&str, &str)> {
        self.suites.iter().flat_map(|(id, suite)| {
            suite
                .scenarios
                .iter()
                .filter_map(move |(scenario, status)| {
                    status
                        .regression
                        .as_ref()
                        .map(|_| (id.as_str(), scenario.as_str()))
                })
        })
    }
}

impl Suite {
    fn update_scenario(&mut self, run: &RunSummary, result: &SafeScenarioResult, comparable: bool) {
        let mut latest = Observation::new(run, result.status, result.detail.map(|d| d.to_string()));
        latest.failing_step = result.failing_step.as_ref().map(|id| id.as_str().into());
        latest.baseline_match = Some(comparable);
        let scenario = self.scenarios.entry(result.id.as_str().into()).or_default();
        if comparable {
            match result.status {
                StepStatus::Pass => scenario.regression = None,
                StepStatus::Fail => scenario.regression = Some(latest.clone()),
                StepStatus::Blocked | StepStatus::NotRun => (),
            }
        }
        scenario.latest = latest;
    }
}

pub(crate) struct Store {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    root: PathBuf,
    #[cfg(target_os = "linux")]
    handle: File,
    _lock: File,
}

impl Store {
    #[cfg(target_os = "linux")]
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        use crate::local_files::{child, options, regular};
        let handle = open_directory(root, true)?;
        let path = child(&handle, "");
        match write_new(&path.join(".gitignore"), b"*\n") {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        let lock = regular(
            &path.join("status.lock"),
            options().write(true).create(true),
        )?;
        // Serialize replay and publication in this worktree as well as the status merge.
        lock.lock()?;
        Ok(Self {
            path,
            root: root.into(),
            handle,
            _lock: lock,
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn open(_: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn load(&self) -> io::Result<Current> {
        match read(&self.path.join(FILE)) {
            Ok(bytes) => {
                let status: Current = serde_json::from_slice(&bytes)?;
                if status.version != 1 {
                    return Err(io::Error::other("unsupported status version"));
                }
                Ok(status)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Current {
                version: 1,
                last_run: Observation::default(),
                suites: BTreeMap::new(),
                candidates: BTreeMap::new(),
            }),
            Err(e) => Err(e),
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn visible(&self) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let actual = open_directory(&self.root, false)?.metadata()?;
        let expected = self.handle.metadata()?;
        if (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
            return Err(io::Error::other("status directory changed"));
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn visible(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(crate) fn save(&self, status: &Current, nonce: &str) -> io::Result<()> {
        self.visible()?;
        let bytes = serde_json::to_vec_pretty(status)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("status is too large"));
        }
        let temporary = self.path.join(format!("status-{nonce}.tmp"));
        write_new(&temporary, &bytes)?;
        let result = fs::rename(&temporary, self.path.join(FILE));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result?;
        self.visible()
    }
}

#[cfg(target_os = "linux")]
fn open_directory(root: &Path, create: bool) -> io::Result<File> {
    use crate::local_files::{RESULTS, child, directory, ensure_dir};
    let mut handle = directory(root)?;
    for component in RESULTS.split('/') {
        let path = child(&handle, component);
        if create {
            ensure_dir(&path)?;
        }
        handle = directory(&path)?;
    }
    Ok(handle)
}
