use super::ReportError;
use std::{
    io,
    path::{Path, PathBuf},
};

pub(super) struct RunDir;
impl RunDir {
    pub(super) fn open(_: &Path, _: &str) -> Result<Self, ReportError> {
        Err(ReportError::UnsupportedPlatform)
    }
    pub(super) fn attachment(&mut self, _: &str, _: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub(super) fn completed(&self, _: &str) -> bool {
        false
    }
    pub(super) fn commit(self, _: &[u8]) -> Result<PathBuf, ReportError> {
        Err(ReportError::UnsupportedPlatform)
    }
}
