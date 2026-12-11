#[cfg(unix)]
pub(crate) use unix::{replace_latest, replace_run_map};

#[cfg(unix)]
mod unix {
    use crate::report::ReportError;
    use std::{
        ffi::{CStr, CString},
        fs::{File, OpenOptions},
        io::{self, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::fs::{MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
    };

    fn open_at(parent: &File, name: &CStr, flags: i32) -> io::Result<File> {
        // SAFETY: parent owns a live directory descriptor and name is NUL-terminated.
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o600,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openat returned a new descriptor, owned only by this File.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    fn results(root: &Path, create: bool) -> io::Result<File> {
        let mut dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(root)?;
        for name in [c".matato-testing", c"results"] {
            // SAFETY: dir owns a live descriptor and name is a valid C string.
            if create && unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
            dir = open_at(&dir, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        }
        Ok(dir)
    }

    pub(crate) fn replace_latest(
        root: &Path,
        id: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, ReportError> {
        replace(root, id, bytes, c"latest.json")
    }

    pub(crate) fn replace_run_map(root: &Path, bytes: &[u8]) -> Result<PathBuf, ReportError> {
        replace(root, &crate::report::new_run_id()?, bytes, c"run-map.html")
    }

    fn replace(root: &Path, id: &str, bytes: &[u8], name: &CStr) -> Result<PathBuf, ReportError> {
        if !crate::contract::is_hex_id(id, 32) {
            return Err(ReportError::InvalidRunId);
        }
        let dir = results(root, true).map_err(|_| ReportError::UnsafeDirectory)?;
        let temp =
            CString::new(format!("latest-{id}.tmp")).map_err(|_| ReportError::InvalidRunId)?;
        let mut file = open_at(&dir, &temp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
            .map_err(|_| ReportError::WriteReport)?;
        let saved = file.write_all(bytes).and_then(|()| {
            // SAFETY: both names are valid C strings under the same live directory.
            let result = unsafe {
                libc::renameat(
                    dir.as_raw_fd(),
                    temp.as_ptr(),
                    dir.as_raw_fd(),
                    name.as_ptr(),
                )
            };
            if result == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
        if saved.is_err() {
            // SAFETY: temp names only this invocation's file under the live directory.
            unsafe { libc::unlinkat(dir.as_raw_fd(), temp.as_ptr(), 0) };
            return Err(ReportError::WriteReport);
        }
        let visible = results(root, false).and_then(|dir| dir.metadata());
        if visible
            .ok()
            .zip(dir.metadata().ok())
            .is_none_or(|(a, b)| (a.dev(), a.ino()) != (b.dev(), b.ino()))
        {
            return Err(ReportError::WriteReport);
        }
        Ok(root
            .join(".matato-testing/results")
            .join(name.to_str().expect("static ASCII filename")))
    }
}

#[cfg(not(unix))]
pub(crate) fn replace_run_map(
    _: &std::path::Path,
    _: &[u8],
) -> Result<std::path::PathBuf, crate::report::ReportError> {
    Err(crate::report::ReportError::UnsupportedPlatform)
}

#[cfg(not(unix))]
pub(crate) fn replace_latest(
    _: &std::path::Path,
    _: &str,
    _: &[u8],
) -> Result<std::path::PathBuf, crate::report::ReportError> {
    Err(crate::report::ReportError::UnsupportedPlatform)
}
