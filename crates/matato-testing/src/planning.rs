//! CLI-independent draft staging and direct terminal review.

use crate::contract::{
    Approval, Binding, CoveredFile, Inputs, Kind, check_candidate_tree, covered_files, git_root,
    nonce, normalized, revision_digest, suite_dir, validate_candidate, validate_id,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MAX_DRAFT: u64 = 4 * 1024 * 1024;
const REFERENCE: &str = "direct controlling terminal confirmation";
type PlanResult<T> = Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    id: String,
    revision: u32,
    plan: String,
    binding: Binding,
    files: BTreeMap<String, CandidateFile>,
    #[serde(default)]
    references: BTreeSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateFile {
    content: String,
    #[serde(default)]
    executable: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Staged {
    id: String,
    approval: Approval,
}

pub enum PlanOutcome {
    Pending(String),
    MissingPlanner,
    Saved(String),
}

/// Pass the configured absolute adapter path explicitly; do not search for one.
pub fn plan(root: &Path, request: &str, adapter: Option<&Path>) -> PlanResult<PlanOutcome> {
    let root = git_root(root)?;
    if request.trim().is_empty() {
        return Err("plan requires a nonblank request");
    }
    let Some(adapter) = adapter else {
        return Ok(PlanOutcome::MissingPlanner);
    };
    let Some(draft) = ask_adapter(&root, request, adapter)? else {
        return Ok(PlanOutcome::MissingPlanner);
    };
    let id = stage_draft(&root, draft)?;
    review_draft(&root, &id)
}

pub fn stage(root: &Path, input: impl Read) -> PlanResult<String> {
    let root = git_root(root)?;
    stage_draft(&root, decode_draft(input)?)
}

pub fn review(root: &Path, id: &str) -> PlanResult<PlanOutcome> {
    review_draft(&git_root(root)?, id)
}

fn decode_draft(input: impl Read) -> PlanResult<Draft> {
    let bytes = read_draft_bytes(input)?;
    serde_json::from_slice(&bytes).map_err(|_| "invalid draft bundle")
}

fn read_draft_bytes(input: impl Read) -> PlanResult<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(MAX_DRAFT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read draft bundle")?;
    if bytes.len() as u64 > MAX_DRAFT {
        return Err("draft bundle is too large");
    }
    Ok(bytes)
}

fn ask_adapter(root: &Path, request: &str, adapter: &Path) -> PlanResult<Option<Draft>> {
    if !adapter.is_absolute() {
        return Err("configure an absolute planning adapter executable path");
    }
    #[cfg(not(target_os = "linux"))]
    return Err("local planning adapter requires Linux");
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(adapter);
        command
            .current_dir(root)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: setsid is async-signal-safe. Detaching removes access to this
        // invocation's controlling terminal, not general filesystem access.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                return Ok(None);
            }
            Err(_) => return Err("cannot start configured planning adapter"),
        };
        let result = (|| {
            #[derive(Serialize)]
            struct Request<'a> {
                version: u32,
                request: &'a str,
            }
            serde_json::to_writer(
                child.stdin.take().expect("piped input"),
                &Request {
                    version: 1,
                    request,
                },
            )
            .map_err(|_| "cannot send request to planning adapter")?;
            read_draft_bytes(child.stdout.take().expect("piped output"))
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child
            .wait()
            .map_err(|_| "cannot wait for planning adapter")?;
        let bytes = result?;
        if !status.success() {
            return Err("planning adapter failed");
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "invalid draft bundle")
    }
}

fn stage_draft(root: &Path, mut draft: Draft) -> PlanResult<String> {
    validate_id(&draft.id).map_err(|_| "invalid draft suite ID")?;
    if draft.revision == 0
        || draft.plan.trim().is_empty()
        || !draft.files.contains_key("suite.json")
    {
        return Err("draft requires a positive revision, plan, and suite.json");
    }
    draft.binding.normalize()?;
    let parent = draft_store(root, true)?;
    let id = nonce()?;
    let dir = parent.join(&id);
    create_dir(&dir, true).map_err(|_| "cannot create private draft directory")?;
    if let Err(error) = write_staged(root, &dir, draft) {
        fs::remove_dir_all(dir).map_err(|_| "cannot remove incomplete draft")?;
        return Err(error);
    }
    Ok(id)
}

fn write_staged(root: &Path, dir: &Path, draft: Draft) -> PlanResult<()> {
    let destination = suite_dir(&draft.id);
    let tree = dir.join("candidate");
    check_dir(&tree, true, true)?;
    let mut files = draft.references;
    for path in &files {
        if !normalized(path)
            || path == &destination
            || path.starts_with(&format!("{destination}/"))
            || path.starts_with(".matato-testing/drafts/")
            || path.starts_with(".matato-testing/results/")
        {
            return Err("reference must name a pre-existing harness file outside the new suite");
        }
    }
    for (path, file) in draft.files {
        if !normalized(&path) || path == "approval.json" {
            return Err("invalid candidate file path");
        }
        let mut parts = path.split('/').peekable();
        let mut target = tree.clone();
        while let Some(part) = parts.next() {
            target.push(part);
            if parts.peek().is_some() {
                check_dir(&target, true, true)?;
            }
        }
        write_new(&target, file.content.as_bytes(), file.executable)?;
        files.insert(format!("{destination}/{path}"));
    }
    let inputs = Inputs::candidate(root, &destination, &tree);
    files.extend(validate_candidate(&inputs, &draft.id, &draft.binding)?);
    let mut approval = Approval {
        version: 1,
        revision: draft.revision,
        digest: String::new(),
        binding: draft.binding,
        plan: draft.plan,
        files,
        reference: String::new(),
    };
    let covered = draft_material(&inputs, &draft.id, &approval)?;
    approval.digest = revision_digest(&draft.id, &approval, &covered);
    let metadata = serde_json::to_vec(&Staged {
        id: draft.id,
        approval,
    })
    .map_err(|_| "cannot encode staged draft")?;
    write_new(&dir.join("draft.json"), &metadata, false)
}

fn draft_store(root: &Path, create: bool) -> PlanResult<PathBuf> {
    let harness = root.join(".matato-testing");
    check_dir(&harness, create, false)?;
    let store = harness.join("drafts");
    check_dir(&store, create, true)?;
    if create {
        let ignore = store.join(".gitignore");
        match fs::symlink_metadata(&ignore) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => write_new(&ignore, b"*\n", false)?,
            Ok(meta) if meta.is_file() && fs::read(&ignore).is_ok_and(|b| b == b"*\n") => (),
            _ => return Err("cannot establish Git ignore rule for drafts"),
        }
    }
    Ok(store)
}

fn read_staged(root: &Path, id: &str) -> PlanResult<(Staged, PathBuf)> {
    if id.len() != 32 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("invalid staged draft ID");
    }
    let dir = draft_store(root, false)?.join(id);
    check_dir(&dir, false, true)?;
    let metadata = dir.join("draft.json");
    if !fs::symlink_metadata(&metadata).is_ok_and(|m| m.is_file()) {
        return Err("staged draft metadata is not a regular file");
    }
    let bytes = fs::read(metadata).map_err(|_| "cannot read staged draft metadata")?;
    let staged: Staged =
        serde_json::from_slice(&bytes).map_err(|_| "invalid staged draft metadata")?;
    validate_id(&staged.id).map_err(|_| "invalid draft suite ID")?;
    if staged.approval.version != 1
        || staged.approval.revision == 0
        || !staged.approval.reference.is_empty()
    {
        return Err("invalid pending draft metadata");
    }
    let tree = dir.join("candidate");
    check_dir(&tree, false, true)?;
    Ok((staged, tree))
}

fn draft_material(
    inputs: &Inputs<'_>,
    id: &str,
    approval: &Approval,
) -> PlanResult<BTreeMap<String, CoveredFile>> {
    let covered = covered_files(inputs, id, &approval.files)?;
    if approval.binding.kind() == Kind::Command {
        let name = format!("{}/plan.md", suite_dir(id));
        if !covered
            .get(&name)
            .is_some_and(|file| file.bytes == approval.plan.as_bytes())
        {
            return Err("command plan.md must match the reviewed plan");
        }
    }
    Ok(covered)
}

fn recheck(root: &Path, tree: &Path, staged: &Staged) -> PlanResult<BTreeMap<String, CoveredFile>> {
    let destination = suite_dir(&staged.id);
    let inputs = Inputs::candidate(root, &destination, tree);
    let required = validate_candidate(&inputs, &staged.id, &staged.approval.binding)?;
    if !required.is_subset(&staged.approval.files) {
        return Err("staged draft no longer covers required inputs");
    }
    check_candidate_tree(tree, &destination, &staged.approval.files, false)?;
    let files = draft_material(&inputs, &staged.id, &staged.approval)?;
    if revision_digest(&staged.id, &staged.approval, &files) != staged.approval.digest {
        return Err("draft or referenced files changed; stage a new draft");
    }
    Ok(files)
}

fn review_draft(root: &Path, id: &str) -> PlanResult<PlanOutcome> {
    let (staged, tree) = read_staged(root, id)?;
    let covered = recheck(root, &tree, &staged)?;
    if let Some(consent) = terminal_review(&staged, &covered)? {
        let saved = save_approved(root, &tree, staged, consent)?;
        return Ok(PlanOutcome::Saved(saved));
    }
    Ok(PlanOutcome::Pending(id.into()))
}

struct Consent {
    revision: u32,
    digest: String,
}

fn terminal_review(
    staged: &Staged,
    covered: &BTreeMap<String, CoveredFile>,
) -> PlanResult<Option<Consent>> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (staged, covered);
        Ok(None)
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let Ok(mut tty) = OpenOptions::new().read(true).write(true).open("/dev/tty") else {
            return Ok(None);
        };
        let fd = tty.as_raw_fd();
        // SAFETY: fd is owned by tty and remains open for this check.
        if !unsafe { libc::tcgetpgrp(fd) == libc::getpgrp() } {
            return Ok(None);
        }
        show_review(&mut tty, staged, covered).map_err(|_| "cannot display terminal review")?;
        // SAFETY: discard input typed before the complete review was displayed.
        if unsafe { libc::tcflush(fd, libc::TCIFLUSH) } != 0 {
            return Err("cannot read fresh terminal confirmation");
        }
        let approval = &staged.approval;
        let expected = format!("{} {}", approval.revision, approval.digest);
        writeln!(
            tty,
            "Type {expected} to save; any other input leaves the draft pending:"
        )
        .map_err(|_| "cannot display terminal prompt")?;
        let mut answer = String::new();
        BufReader::new(tty.take(128))
            .read_line(&mut answer)
            .map_err(|_| "cannot read terminal confirmation")?;
        Ok(
            (answer.strip_suffix('\n') == Some(expected.as_str())).then(|| Consent {
                revision: approval.revision,
                digest: approval.digest.clone(),
            }),
        )
    }
}

fn show_review(
    tty: &mut File,
    staged: &Staged,
    covered: &BTreeMap<String, CoveredFile>,
) -> io::Result<()> {
    let approval = &staged.approval;
    writeln!(
        tty,
        "Suite: {}\nRevision: {}\nDigest: {}\nExact binding: {:?}",
        staged.id, approval.revision, approval.digest, approval.binding
    )?;
    writeln!(
        tty,
        "Review target, fixtures, initial state, inputs, steps, assertions, side effects, cleanup, and exclusions."
    )?;
    writeln!(tty, "Plan (escaped UTF-8, one quoted string per line):")?;
    show_text(tty, &approval.plan)?;
    for (path, file) in covered {
        writeln!(tty, "File: {path:?}; executable: {}", file.executable)?;
        match std::str::from_utf8(&file.bytes) {
            Ok(text) => show_text(tty, text)?,
            Err(_) => {
                for chunk in file.bytes.chunks(32) {
                    for byte in chunk {
                        write!(tty, "{byte:02x}")?;
                    }
                    writeln!(tty)?;
                }
            }
        }
    }
    Ok(())
}

fn show_text(tty: &mut File, text: &str) -> io::Result<()> {
    if text.is_empty() {
        return writeln!(tty, "\"\"");
    }
    for line in text.split_inclusive('\n') {
        writeln!(tty, "{line:?}")?;
    }
    Ok(())
}

fn save_approved(
    root: &Path,
    tree: &Path,
    mut staged: Staged,
    consent: Consent,
) -> PlanResult<String> {
    if consent.revision != staged.approval.revision || consent.digest != staged.approval.digest {
        return Err("confirmation does not match the staged revision");
    }
    check_dir(&root.join(".matato-testing/suites"), true, false)?;
    recheck(root, tree, &staged)?;
    staged.approval.reference = REFERENCE.into();
    let approval = serde_json::to_vec_pretty(&staged.approval)
        .map_err(|_| "cannot encode approval sidecar")?;
    let sidecar = tree.join("approval.json");
    write_new(&sidecar, &approval, false)?;
    if let Err(error) = publish_directory(tree, &root.join(suite_dir(&staged.id))) {
        fs::remove_file(sidecar).map_err(|_| "cannot remove unpublished approval sidecar")?;
        return Err(error);
    }
    Ok(staged.id)
}

fn check_dir(path: &Path, create: bool, private: bool) -> PlanResult<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if private && m.permissions().mode() & 0o077 != 0 {
                    return Err("draft directory is not private");
                }
            }
            Ok(())
        }
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
            create_dir(path, private).map_err(|_| "cannot create planning directory")
        }
        _ => Err("expected a real planning directory (no symlinks)"),
    }
}

fn create_dir(path: &Path, private: bool) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn write_new(path: &Path, bytes: &[u8], executable: bool) -> PlanResult<()> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if executable { 0o700 } else { 0o600 });
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|_| "cannot write private planning file")
}

#[cfg(target_os = "linux")]
fn publish_directory(source: &Path, dest: &Path) -> PlanResult<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source =
        CString::new(source.as_os_str().as_bytes()).map_err(|_| "invalid draft directory")?;
    let dest = CString::new(dest.as_os_str().as_bytes()).map_err(|_| "invalid suite directory")?;
    // SAFETY: both C strings live through the call. RENAME_NOREPLACE makes
    // even an existing empty directory a collision, not a replacement.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            dest.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    if io::Error::last_os_error().kind() == io::ErrorKind::AlreadyExists {
        return Err("suite already exists; cannot replace it");
    }
    Err("cannot atomically publish approved suite")
}

#[cfg(not(target_os = "linux"))]
fn publish_directory(_: &Path, _: &Path) -> PlanResult<()> {
    Err("atomic suite publication requires Linux")
}
