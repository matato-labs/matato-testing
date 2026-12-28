use cucumber::{StatsWriter as _, World as _, cli, tag::Ext as _};
use std::any::{Any, TypeId, type_name};
use std::collections::HashMap;

#[derive(Default, Debug, cucumber::World)]
pub struct World {
    state: HashMap<TypeId, Box<dyn Any>>,
}

impl World {
    pub fn put<T: 'static>(&mut self, value: T) {
        self.state.insert(TypeId::of::<T>(), Box::new(value));
    }

    #[track_caller]
    pub fn take<T: 'static>(&mut self) -> T {
        *self
            .state
            .remove(&TypeId::of::<T>())
            .and_then(|v| v.downcast().ok())
            .unwrap_or_else(|| panic!("No scenario state for {}", type_name::<T>()))
    }
    #[track_caller]
    pub fn get<T: 'static>(&self) -> &T {
        self.state
            .get(&TypeId::of::<T>())
            .and_then(|v| v.downcast_ref())
            .unwrap_or_else(|| panic!("No scenario state for {}", type_name::<T>()))
    }
}

pub fn run(features: &str) {
    // Combine user filters with the build's capabilities, even for explicit tags.
    let mut cli = cli::Opts::<_, _, _, cli::Empty>::parsed();
    let names = cli.re_filter.take();
    let selection = cli.tags_filter.take();
    let live = std::env::var("MATATO_TEST_LIVE").unwrap_or_default();
    let suite = World::cucumber().fail_on_skipped().with_cli(cli);
    let result =
        futures::executor::block_on(suite.filter_run(features, move |feature, rule, scenario| {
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
        }));
    assert!(!result.execution_has_failed(), "Cucumber scenarios failed");
    assert!(result.passed_steps() > 0, "No steps matched in {features}");
}
