use serde::{Deserialize, de::IgnoredAny};
use std::{
    collections::BTreeSet,
    ffi::CString,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, ErrorKind, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};
use tar::{Archive, EntryType};

#[cfg(test)]
mod tests;
mod upload;

const CATALOG: &str = ".matato-testing";
const MIB: u64 = 1024 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

// Resolve each component from a pinned directory, not through a checked-then-reopened path.
fn pinned(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

fn private_directory(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Err(err) if err.kind() == ErrorKind::AlreadyExists => Ok(()),
        other => other,
    }
}

pub(super) fn inputs(root: &Path) -> io::Result<File> {
    upload::build(root)
}

pub(super) fn import(root: &Path, mut bundle: File) -> io::Result<u8> {
    let size = bundle.metadata()?.len();
    if size > 24 * MIB {
        return Err(invalid("result bundle exceeds 24 MiB"));
    }
    bundle.rewind()?;
    let catalog = directory(&pinned(&directory(root)?).join(CATALOG))?;
    let dest = pinned(&catalog).join("results");
    private_directory(&dest)?;
    let results = directory(&dest)?;
    let temp = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(pinned(&results))?;
    let stage = directory(temp.path())?;
    let mut ids = BTreeSet::new();
    // Raw iteration rejects sparse and extension records rather than interpreting their metadata.
    for entry in Archive::new(bundle.take(size)).entries()?.raw(true) {
        stage_entry(&stage, &mut ids, entry?)?;
    }
    let code = verdict(&pinned(&stage).join("latest.json"))?;
    publish(&stage, &results, &ids)?;
    let visible = root.join(CATALOG).join("results");
    let mut output = io::stdout().lock();
    for id in ids {
        writeln!(
            output,
            "Local screenshot report: {}",
            visible.join("runs").join(id).join("report.md").display()
        )?;
    }
    writeln!(
        output,
        "Local report: {}",
        visible.join("latest.json").display()
    )?;
    Ok(code)
}

fn run_file(name: &str) -> Option<(&str, &str, u64)> {
    let (id, file) = name.strip_prefix("runs/")?.split_once('/')?;
    if id.len() != 32 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    if file == "report.md" {
        return Some((id, file, 8 * MIB));
    }
    let number = file.strip_prefix("screenshot-")?.strip_suffix(".png")?;
    (number.len() == 6 && number.bytes().all(|b| b.is_ascii_digit())).then_some((id, file, 2 * MIB))
}

fn stage_entry<R: Read>(
    stage: &File,
    ids: &mut BTreeSet<String>,
    mut entry: tar::Entry<'_, R>,
) -> io::Result<()> {
    match entry.header().entry_type() {
        EntryType::Directory if entry.size() == 0 => return Ok(()), // Never materialize tar directories.
        EntryType::Regular => (),
        _ => return Err(invalid("invalid result file type")),
    }
    let path = entry.path_bytes();
    let name = std::str::from_utf8(path.strip_prefix(b"./").unwrap_or(&path))
        .map_err(|_| invalid("invalid result path"))?;
    let (dest, limit) = if name == "latest.json" {
        (pinned(stage).join("latest.json"), 8 * MIB)
    } else {
        let (id, file, limit) = run_file(name).ok_or_else(|| invalid("unexpected result file"))?;
        let run = pinned(stage).join(id);
        if ids.insert(id.into()) {
            DirBuilder::new().mode(0o700).create(&run)?;
        }
        (run.join(file), limit)
    };
    let size = entry.size();
    if size > limit {
        return Err(invalid("result file too large"));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    if io::copy(&mut entry, &mut file)? != size {
        return Err(invalid("truncated result file"));
    }
    Ok(())
}

fn verdict(latest: &Path) -> io::Result<u8> {
    #[derive(Deserialize)]
    struct Snapshot {
        status: String,
        runner_error: Option<IgnoredAny>,
    }
    let snapshot: Snapshot = serde_json::from_str(&fs::read_to_string(latest)?)?;
    let code = match snapshot.status.as_str() {
        "pass" => 0,
        "fail" => 1,
        "blocked" => 2,
        _ => return Err(invalid("invalid report status")),
    };
    Ok(if snapshot.runner_error.is_some() {
        3
    } else {
        code
    })
}

fn move_run(from: &File, to: &File, id: &str) -> io::Result<()> {
    let id = CString::new(id)?;
    // SAFETY: both directories are open; id is a single validated, NUL-terminated component.
    let result = unsafe {
        libc::renameat2(
            from.as_raw_fd(),
            id.as_ptr(),
            to.as_raw_fd(),
            id.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn publish(stage: &File, results: &File, ids: &BTreeSet<String>) -> io::Result<()> {
    let latest = pinned(results).join("latest.json");
    match fs::symlink_metadata(&latest) {
        Ok(meta) if !meta.is_file() => return Err(invalid("unsafe latest.json")),
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => (),
    }
    let runs = pinned(results).join("runs");
    if !ids.is_empty() {
        private_directory(&runs)?;
    }
    let runs = match directory(&runs) {
        Ok(dir) => dir,
        Err(e) if e.kind() == ErrorKind::NotFound && ids.is_empty() => {
            return fs::rename(pinned(stage).join("latest.json"), latest);
        }
        Err(e) => return Err(e),
    };
    let mut moved = Vec::new();
    let commit = ids
        .iter()
        .try_for_each(|id| {
            move_run(stage, &runs, id)?;
            moved.push(id);
            Ok(())
        })
        .and_then(|()| fs::rename(pinned(stage).join("latest.json"), latest));
    if commit.is_err() {
        for id in moved {
            move_run(&runs, stage, id)?;
        }
    }
    commit
}
