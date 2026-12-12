//! Process-wide cancellation shared by the replay adapters.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static CANCELLED: AtomicBool = AtomicBool::new(false);

pub fn is_cancelled() -> bool {
    CANCELLED.load(Relaxed)
}

/// The cancellation flag stays set until process exit.
pub fn install_ctrl_c_handler() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use std::sync::OnceLock;
        static INSTALL: OnceLock<Result<(), String>> = OnceLock::new();
        INSTALL
            .get_or_init(|| install_handler(libc::SIGINT))
            .clone()
    }
    #[cfg(not(target_os = "linux"))]
    Err("signal handling requires Linux".into())
}

/// Allow bounded cleanup on SIGINT and SIGTERM during supervised replay.
pub fn install_shutdown_handlers() -> Result<(), String> {
    install_ctrl_c_handler()?;
    #[cfg(target_os = "linux")]
    return install_handler(libc::SIGTERM);
    #[cfg(not(target_os = "linux"))]
    Err("signal handling requires Linux".into())
}

#[cfg(target_os = "linux")]
fn install_handler(signal: libc::c_int) -> Result<(), String> {
    extern "C" fn cancel(_: libc::c_int) {
        CANCELLED.store(true, Relaxed);
    }
    // SAFETY: initialize the action before registration; the handler only sets an atomic flag.
    let result = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = cancel as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(signal, &action, std::ptr::null_mut())
    };
    if result == -1 {
        Err(format!(
            "install cancellation handler: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}
