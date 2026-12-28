#[path = "bdd/world.rs"]
mod scenarios;
pub use scenarios::World;
mod adapter_evidence;
mod browser;
#[path = "cli.rs"]
mod cli_steps;
mod devpod;
mod interactive_browser;
mod report;
mod verification;

#[cucumber::given("an empty temporary project directory")]
fn project(world: &mut World) {
    world.put(tempfile::tempdir().unwrap());
}

#[cucumber::given("a dedicated loopback endpoint for replay")]
fn endpoint(world: &mut World) {
    world.put(std::net::TcpListener::bind("127.0.0.1:0").unwrap());
}

fn main() {
    scenarios::run("tests/features/external");
}
