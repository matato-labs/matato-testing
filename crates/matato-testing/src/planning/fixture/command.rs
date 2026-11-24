//! Authorization for existing, operator-pinned command fixture entrypoints.

use super::{PlanResult, check_origin, sha256};
use crate::contract::{
    Binding, CommandSpec, CoveredFile, LoadedSuite, Project, RuntimeProfile, suite_dir,
};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CommandPolicy {
    pub(super) profile: String,
    target: String,
    files: BTreeMap<String, String>,
    scenarios: BTreeMap<String, CommandSpec>,
}

impl CommandPolicy {
    pub(super) fn authorize(
        &self,
        binding: &Binding,
        suite: &LoadedSuite,
        covered: &BTreeMap<String, CoveredFile>,
    ) -> PlanResult<()> {
        if binding
            != &(Binding::Command {
                profile: self.profile.clone(),
            })
        {
            return Err("candidate profile does not match operator policy");
        }
        check_origin(&self.target)?;
        self.check_files(&suite.suite.id, covered)?;
        let project: Project =
            serde_json::from_slice(&covered[".matato-testing/project.json"].bytes)
                .map_err(|_| "invalid pinned project")?;
        let approved = project
            .profiles
            .into_iter()
            .find(|p| p.id == self.profile)
            .ok_or("operator profile not present in pinned project")?;
        self.check_lifecycle(&approved.runtime, suite)?;
        for scenario in &suite.suite.scenarios {
            let approved = self
                .scenarios
                .get(&scenario.id)
                .ok_or("scenario invocation is not authorized")?;
            if !self.matches(approved, &scenario.replay, &suite.root) {
                return Err("scenario program, cwd, args or timeout is not authorized");
            }
        }
        Ok(())
    }

    fn check_files(&self, id: &str, covered: &BTreeMap<String, CoveredFile>) -> PlanResult<()> {
        let prefix = format!("{}/", suite_dir(id));
        let mut references = 0;
        for (name, file) in covered {
            if let Some(path) = name.strip_prefix(&prefix) {
                if file.executable || !matches!(path, "plan.md" | "suite.json") {
                    return Err(
                        "verified command cannot add executable or auxiliary candidate files",
                    );
                }
            } else {
                references += 1;
                if !self
                    .files
                    .get(name)
                    .is_some_and(|digest| *digest == sha256(&file.bytes))
                {
                    return Err("command input is not pinned by operator policy");
                }
            }
        }
        if references != self.files.len() {
            return Err("candidate does not cover all pinned command files");
        }
        Ok(())
    }

    fn check_lifecycle(&self, approved: &RuntimeProfile, suite: &LoadedSuite) -> PlanResult<()> {
        let RuntimeProfile::Managed {
            target,
            start,
            readiness,
            stop,
        } = &suite.profile
        else {
            return Err("command verification requires managed cleanup");
        };
        let RuntimeProfile::Managed {
            target: fixed,
            start: a,
            readiness: b,
            stop: c,
        } = approved
        else {
            return Err("operator pinned profile must be managed");
        };
        if target != &self.target
            || target != fixed
            || ![a, b, c]
                .into_iter()
                .zip([start, readiness, stop])
                .all(|(approved, actual)| self.matches(approved, actual, &suite.root))
        {
            return Err("profile target or lifecycle does not match the pinned inputs");
        }
        Ok(())
    }

    fn matches(&self, approved: &CommandSpec, actual: &CommandSpec, root: &Path) -> bool {
        let Some(program) = approved.program.to_str() else {
            return false;
        };
        crate::contract::normalized(program)
            && ![
                ".matato-testing/drafts/",
                ".matato-testing/results/",
                ".matato-testing/suites/",
            ]
            .iter()
            .any(|prefix| program.starts_with(prefix))
            && self.files.contains_key(program)
            && actual.program == root.join(program)
            && actual.cwd
                == if approved.cwd == Path::new(".") {
                    root.into()
                } else {
                    root.join(&approved.cwd)
                }
            && actual.args == approved.args
            && actual.timeout_ms == approved.timeout_ms
    }
}
