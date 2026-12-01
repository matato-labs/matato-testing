//! A baseline is an all-pass observation of one approved manifest and target.

use crate::{
    contract::{self, Resolved, sha256},
    evidence::SafeRevision,
    local_files,
    report::SuiteRow,
};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Deserialize, Serialize)]
pub(crate) struct Baseline {
    version: u8,
    suite: String,
    pub(crate) manifest_sha256: String,
    pub(crate) binding_sha256: String,
    pub(crate) scenarios: Vec<String>,
    run: String,
    commit: String,
    clean: bool,
}

pub(crate) fn active(root: &Path, id: &str) -> Option<(String, Baseline)> {
    if contract::validate_id(id).is_err() {
        return None;
    }
    let path = contract::real_path(
        root,
        &format!("{}/baseline.json", contract::suite_dir(id)),
        false,
    )
    .ok()?;
    let bytes = local_files::read(&path).ok()?;
    let baseline: Baseline = serde_json::from_slice(&bytes).ok()?;
    (baseline.version == 1 && baseline.suite == id).then(|| (sha256(&bytes), baseline))
}

pub(crate) struct Candidate {
    bytes: Vec<u8>,
    approved: String,
    pub(crate) binding: String,
    prior: Option<(String, Option<String>)>,
}

impl Candidate {
    pub(crate) fn open(
        root: &Path,
        id: &str,
        approved: &str,
    ) -> Result<(Self, Resolved), &'static str> {
        contract::validate_id(id).map_err(|_| "baseline approval requires a suite ID")?;
        let bytes = candidate_bytes(root, id).map_err(|_| "cannot read the candidate manifest")?;
        if sha256(&bytes) != approved {
            return Err("candidate does not match the approved SHA-256 digest");
        }
        let resolved = contract::direct_candidate(&bytes, id)?;
        let Resolved::Http(_, target) = &resolved else {
            unreachable!("direct candidates resolve to HTTP")
        };
        let prior =
            saved_manifest(root, id).map_err(|_| "cannot replace the saved suite safely")?;
        Ok((
            Self {
                bytes,
                approved: approved.into(),
                binding: sha256(target.as_str().as_bytes()),
                prior,
            },
            resolved,
        ))
    }

    pub(crate) fn current(&self, root: &Path, id: &str) -> bool {
        candidate_bytes(root, id).is_ok_and(|bytes| bytes == self.bytes)
            && saved_manifest(root, id).is_ok_and(|bytes| bytes == self.prior)
    }

    pub(crate) fn publish(
        &self,
        results: &Path,
        root: &Path,
        row: &SuiteRow,
        run: &str,
        revision: &SafeRevision,
    ) -> io::Result<()> {
        let id = row.id.as_str();
        let baseline = Baseline {
            version: 1,
            suite: id.into(),
            manifest_sha256: self.approved.clone(),
            binding_sha256: self.binding.clone(),
            scenarios: row.scenarios.iter().map(|s| s.id.as_str().into()).collect(),
            run: run.into(),
            commit: revision
                .commit()
                .ok_or_else(|| io::Error::other("missing tested commit"))?
                .into(),
            clean: revision.clean,
        };
        let pending = results.join(format!("publish-{run}"));
        local_files::mkdir(&pending)?;
        let result = self.install(root, id, &pending, baseline);
        let _ = fs::remove_dir_all(&pending);
        result
    }

    #[cfg(target_os = "linux")]
    fn install(&self, root: &Path, id: &str, pending: &Path, baseline: Baseline) -> io::Result<()> {
        use local_files::{child, directory, ensure_dir};
        local_files::write_new(&pending.join("suite.json"), &self.bytes)?;
        local_files::write_new(
            &pending.join("baseline.json"),
            &serde_json::to_vec_pretty(&baseline)?,
        )?;
        let project = directory(&child(&directory(root)?, ".matato-testing"))?;
        let suites = child(&project, "suites");
        ensure_dir(&suites)?;
        let suites = directory(&suites)?;
        if !self.current(root, id) {
            return Err(io::Error::other("candidate or saved suite changed"));
        }
        swap(pending, &child(&suites, id), self.prior.is_some())
    }

    #[cfg(not(target_os = "linux"))]
    fn install(&self, _: &Path, _: &str, _: &Path, _: Baseline) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

fn candidate_bytes(root: &Path, id: &str) -> io::Result<Vec<u8>> {
    let path = contract::real_path(
        root,
        &format!("{}/candidates/{id}.json", local_files::RESULTS),
        false,
    )?;
    local_files::read(&path)
}

fn saved_manifest(root: &Path, id: &str) -> io::Result<Option<(String, Option<String>)>> {
    let dir = match contract::real_path(root, &contract::suite_dir(id), true) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // Exchange only direct suites. Never discard arbitrary files or verification receipts.
    for entry in dir.read_dir()? {
        let entry = entry?;
        if !matches!(
            entry.file_name().to_str(),
            Some("suite.json" | "baseline.json")
        ) || !entry.file_type()?.is_file()
        {
            return Err(io::Error::other("unexpected file in saved suite"));
        }
    }
    let bytes = local_files::read(&dir.join("suite.json"))?;
    if !contract::identity(&bytes, id).is_ok_and(|identity| identity.direct_http) {
        return Err(io::Error::other("saved suite is not direct HTTP"));
    }
    let baseline = match local_files::read(&dir.join("baseline.json")) {
        Ok(bytes) => Some(sha256(&bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    Ok(Some((sha256(&bytes), baseline)))
}

#[cfg(target_os = "linux")]
fn swap(source: &Path, dest: &Path, replace: bool) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())?;
    let dest = CString::new(dest.as_os_str().as_bytes())?;
    let flag = if replace {
        libc::RENAME_EXCHANGE
    } else {
        libc::RENAME_NOREPLACE
    };
    // Both paths are NUL-terminated and the rename publishes both files together.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            dest.as_ptr(),
            flag,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
