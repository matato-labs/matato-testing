pub const VERSION: u32 = 1;

pub(super) fn check_version(kind: &str, version: u32) -> Result<(), String> {
    if version == VERSION {
        Ok(())
    } else {
        Err(format!(
            "unsupported {kind} version {version}; expected {VERSION}"
        ))
    }
}
