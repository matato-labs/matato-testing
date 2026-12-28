#[cfg(feature = "browser")]
pub mod browser_replay;
pub mod contract;
pub mod describe;
pub mod evidence;
pub mod execution;
pub mod http_replay;
mod parallel;
pub mod planning;
pub mod report;
pub mod runtime;
mod terminal;

#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/bdd/world.rs"]
mod scenarios;

#[cfg(all(test, target_os = "linux"))]
// The CLI archive module refers to the library by its package name.
extern crate self as matato_testing;

#[cfg(all(test, target_os = "linux"))]
mod local {
    mod archive;
    #[path = "../../tests/bdd/archive.rs"]
    mod steps;
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/bdd/map.rs"]
mod map_steps;

#[cfg(test)]
fn main() {
    #[cfg(all(target_os = "linux", feature = "browser"))]
    if std::env::args().nth(1).as_deref() == Some("--ctrl-c-worker") {
        return crate::browser_replay::interactive::steps::ctrl_c_worker();
    }

    #[cfg(target_os = "linux")]
    scenarios::run("tests/features/lib");
}
