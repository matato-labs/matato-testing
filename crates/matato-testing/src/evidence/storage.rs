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

fn parents(root: &Path, names: &[&str], create: bool) -> io::Result<File> {
    let mut dir = directory(root)?;
    for name in names {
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

const RUNS: &[&str] = &[".matato-testing", "results", "runs"];

impl RunDir {
    pub(super) fn open(root: &Path, id: &str) -> Result<Self, ReportError> {
        directory(root).map_err(|_| ReportError::UnsafeDirectory)?;
        let root = root
            .canonicalize()
            .map_err(|_| ReportError::UnsafeDirectory)?;
        let parent = parents(&root, RUNS, true).map_err(|_| ReportError::UnsafeDirectory)?;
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
        let parent = parents(&self.root, RUNS, false)?;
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
