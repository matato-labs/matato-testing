use cucumber::{StatsWriter as _, World as _, cli, tag::Ext as _};
use std::any::Any;

mod adapter_evidence;
mod browser;
#[path = "cli.rs"]
mod cli_steps;
mod devpod;
mod interactive_browser;
mod report;
mod verification;

#[derive(Default, Debug, cucumber::World)]
struct World {
    state: std::collections::HashMap<std::any::TypeId, Box<dyn Any>>,
}

impl World {
    fn put<T: 'static>(&mut self, value: T) {
        self.state
            .insert(std::any::TypeId::of::<T>(), Box::new(value));
    }
    #[track_caller]
    fn take<T: 'static>(&mut self) -> T {
        *self
            .state
            .remove(&std::any::TypeId::of::<T>())
            .and_then(|v| v.downcast().ok())
            .unwrap_or_else(|| panic!("missing {}", std::any::type_name::<T>()))
    }
}

#[cucumber::given("an empty temporary project directory")]
fn project(world: &mut World) {
    world.put(tempfile::tempdir().unwrap());
}

#[cucumber::given("a dedicated loopback endpoint for replay")]
fn endpoint(world: &mut World) {
    world.put(std::net::TcpListener::bind("127.0.0.1:0").unwrap());
}

fn main() {
    let mut options = cli::Opts::<_, _, _, cli::Empty>::parsed();
    let selection = options.tags_filter.take();
    let names = options.re_filter.take();
    let live = std::env::var("MATATO_TEST_LIVE").unwrap_or_default();
    let suite = World::cucumber().fail_on_skipped().with_cli(options);
    let result = futures::executor::block_on(suite.filter_run(
        "tests/features/external",
        move |feature, rule, scenario| {
            let tags = feature
                .tags
                .iter()
                .chain(rule.into_iter().flat_map(|r| &r.tags))
                .chain(&scenario.tags);
            let has = |name: &str| tags.clone().any(|tag| tag == name);
            (!has("linux") || cfg!(target_os = "linux"))
                && (!has("unix") || cfg!(unix))
                && (!has("browser") || cfg!(feature = "browser"))
                && (!has("live_browser") || live == "browser")
                && (!has("live_devpod") || live == "devpod")
                && names.as_ref().is_none_or(|re| re.is_match(&scenario.name))
                && selection.as_ref().is_none_or(|expr| expr.eval(tags))
        },
    ));
    assert!(!result.execution_has_failed(), "Cucumber scenarios failed");
    assert!(result.passed_steps() > 0, "No external scenarios matched");
}
