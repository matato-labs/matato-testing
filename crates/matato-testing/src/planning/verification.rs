use super::{
    CandidateFile, Draft, PlanResult, Staged, check_dir, create_dir, draft_store, fixture::Policy,
    publish_directory, read_staged, recheck, stage_draft, write_new,
};
use crate::{
    contract::{
        CoveredFile, Inputs, Resolved, nonce, project_root, suite_dir, verification_digest,
        verified_candidate,
    },
    evidence::Diagnostic,
    execution::{self, Output},
    runtime,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

struct Candidate {
    draft_id: String,
    staged: Staged,
    tree: PathBuf,
    covered: BTreeMap<String, CoveredFile>,
}

impl Candidate {
    fn open(root: &Path, id: &str) -> PlanResult<Self> {
        let (staged, tree) = read_staged(root, id)?;
        let covered = recheck(root, &tree, &staged)?;
        Ok(Self {
            draft_id: id.into(),
            staged,
            tree,
            covered,
        })
    }

    fn current(&self, root: &Path) -> bool {
        read_staged(root, &self.draft_id).is_ok_and(|(staged, tree)| {
            staged.id == self.staged.id
                && staged.approval.digest == self.staged.approval.digest
                && staged.retry == self.staged.retry
                && recheck(root, &tree, &staged).is_ok()
        })
    }

    fn directory(&self) -> &Path {
        self.tree
            .parent()
            .expect("staged tree is inside a draft directory")
    }

    fn manifest(&self) -> &[u8] {
        &self.covered[&format!("{}/suite.json", suite_dir(&self.staged.id))].bytes
    }

    fn prepare(&self, root: &Path, policy: &Policy) -> Result<Resolved, Diagnostic> {
        if !cfg!(target_os = "linux") {
            return Err(Diagnostic::PlatformUnavailable);
        }
        let destination = suite_dir(&self.staged.id);
        let prefix = format!("{destination}/");
        if self
            .covered
            .iter()
            .any(|(name, file)| name.starts_with(&prefix) && file.executable)
        {
            return Err(Diagnostic::UnsupportedCandidate);
        }
        let inputs = Inputs::candidate(root, &destination, &self.tree);
        let suite = verified_candidate(
            &inputs,
            self.manifest(),
            &self.staged.id,
            &self.staged.approval.binding,
        )
        .map_err(|_| Diagnostic::UnsupportedCandidate)?;
        if self
            .staged
            .retry
            .as_ref()
            .is_some_and(|original| original != &policy.ticket())
        {
            return Err(Diagnostic::FixturePolicy);
        }
        policy
            .authorize(&self.staged.approval.binding, &suite, &self.covered)
            .map_err(|_| Diagnostic::FixturePolicy)?;
        write_new(&self.directory().join("attempted"), b"", false)
            .map_err(|_| Diagnostic::CandidateAttempted)?;
        Ok(suite)
    }
}

/// The operator policy is independent of the draft. The only publication path
/// consumes a real observation and a committed report from this invocation.
pub fn verify(root: &Path, id: &str, policy: &Path) -> PlanResult<Output> {
    let root = project_root(root)?;
    let run_id = nonce()?;
    let Ok(candidate) = Candidate::open(&root, id) else {
        return execution::run_candidate(
            &root,
            &run_id,
            "verify",
            Err(Diagnostic::StaleCandidate),
            || false,
        );
    };
    let policy = Policy::load(policy).map_err(|_| Diagnostic::FixturePolicy);
    let digest = policy
        .as_ref()
        .map_or("no-policy", |policy| policy.digest.as_str());
    let selector = format!("verify.{}.{digest}", candidate.staged.approval.digest);
    let mut output = execution::run_candidate(
        &root,
        &run_id,
        &selector,
        policy
            .as_ref()
            .map_err(|e| *e)
            .and_then(|policy| candidate.prepare(&root, policy)),
        || candidate.current(&root) && policy.as_ref().is_ok_and(Policy::current),
    )?;
    if let Ok(policy) = policy {
        complete(&root, &candidate, &policy, &run_id, &mut output);
    }
    Ok(output)
}

fn complete(
    root: &Path,
    candidate: &Candidate,
    policy: &Policy,
    run_id: &str,
    output: &mut Output,
) {
    match output.code {
        0 => match publish(root, candidate, policy, run_id) {
            Ok(()) => output
                .summary
                .push_str(&format!("\nSaved verified suite: {}", candidate.staged.id)),
            Err(error) => {
                output.code = 3;
                output
                    .summary
                    .push_str(&format!("\nNot published: {error}"));
            }
        },
        1 if candidate.staged.retry.is_none()
            && !runtime::is_cancelled()
            && write_new(
                &candidate.directory().join("retry-ready"),
                policy.ticket().as_bytes(),
                false,
            )
            .is_ok() =>
        {
            output.summary.push_str(
                "\nOne unchanged replay revision is available after the fixture is fresh or reset.",
            );
        }
        _ => (),
    }
}

fn publish(root: &Path, candidate: &Candidate, policy: &Policy, run_id: &str) -> PlanResult<()> {
    let pending = draft_store(root, false)?.join(nonce()?);
    create_dir(&pending, true).map_err(|_| "cannot create private publication directory")?;
    let result = (|| {
        let prefix = suite_dir(&candidate.staged.id);
        let mut approval = candidate.staged.approval.clone();
        approval.digest = verification_digest(&approval.digest, &policy.digest, run_id);
        approval.fixture_policy = Some(policy.digest.clone());
        approval.reference = run_id.into();
        for (name, file) in &candidate.covered {
            if let Some(path) = name.strip_prefix(&prefix).and_then(|p| p.strip_prefix('/')) {
                let dest = pending.join(path);
                fs::create_dir_all(dest.parent().expect("path is within candidate"))
                    .map_err(|_| "cannot create publication directory")?;
                write_new(&dest, &file.bytes, file.executable)?;
            }
        }
        let metadata =
            serde_json::to_vec_pretty(&approval).map_err(|_| "cannot encode verification")?;
        write_new(&pending.join("verification.json"), &metadata, false)?;
        check_dir(&root.join(".matato-testing/suites"), true, false)?;
        if runtime::is_cancelled() || !candidate.current(root) || !policy.current() {
            return Err(
                "run cancelled or verified candidate, covered inputs, or fixture policy changed",
            );
        }
        publish_directory(&pending, &root.join(prefix))
    })();
    if result.is_err() {
        fs::remove_dir_all(&pending).map_err(|_| "cannot remove unpublished private snapshot")?;
    }
    result
}

/// Permit one feedback-driven retry after an assertion failure and successful
/// cleanup. The new revision cannot alter inputs, assertions or timing.
pub fn revise(root: &Path, id: &str) -> PlanResult<String> {
    let root = project_root(root)?;
    let candidate = Candidate::open(&root, id)?;
    if candidate.staged.retry.is_some() {
        return Err("the one automatic revision has already been used");
    }
    let ticket = fs::read_to_string(candidate.directory().join("retry-ready")).map_err(
        |_| "revision requires a completed first assertion failure with no cleanup failure",
    )?;
    let draft = retry_draft(&candidate)?;
    write_new(&candidate.directory().join("revision-used"), b"", false)
        .map_err(|_| "the one automatic revision has already been reserved")?;
    let child = stage_draft(&root, draft, Some(ticket))?;
    let references_match = Candidate::open(&root, &child).is_ok_and(|new| {
        new.covered.iter().all(|(name, file)| {
            candidate
                .covered
                .get(name)
                .is_some_and(|old| old.bytes == file.bytes && old.executable == file.executable)
        })
    });
    if !references_match {
        fs::remove_dir_all(draft_store(&root, false)?.join(&child))
            .map_err(|_| "cannot remove stale revision")?;
        return Err("covered references changed during revision");
    }
    Ok(child)
}

fn retry_draft(candidate: &Candidate) -> PlanResult<Draft> {
    let prior = &candidate.staged.approval;
    let revision = prior
        .revision
        .checked_add(1)
        .ok_or("cannot increment revision")?;
    let prefix = format!("{}/", suite_dir(&candidate.staged.id));
    let mut files = BTreeMap::new();
    let mut references = std::collections::BTreeSet::new();
    for (name, file) in &candidate.covered {
        if let Some(path) = name.strip_prefix(&prefix) {
            let content =
                String::from_utf8(file.bytes.clone()).map_err(|_| "invalid staged UTF-8 file")?;
            files.insert(
                path.into(),
                CandidateFile {
                    content,
                    executable: file.executable,
                },
            );
        } else {
            references.insert(name.clone());
        }
    }
    Ok(Draft {
        id: candidate.staged.id.clone(),
        revision,
        plan: prior.plan.clone(),
        binding: prior.binding.clone(),
        files,
        references,
    })
}
