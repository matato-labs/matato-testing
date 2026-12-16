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
    pub fn get<T: 'static>(&self) -> &T {
        self.state
            .get(&TypeId::of::<T>())
            .and_then(|v| v.downcast_ref())
            .unwrap_or_else(|| panic!("No scenario state for {}", type_name::<T>()))
    }
}

pub fn run(features: &str) {
    #[cfg(feature = "browser")]
    if std::env::args().nth(1).as_deref() == Some("--ctrl-c-worker") {
        return crate::browser_replay::interactive::steps::ctrl_c_worker();
    }
    // Combine user filters with the build's capabilities, even for explicit tags.
    let mut cli = cli::Opts::<_, _, _, cli::Empty>::parsed();
    let names = cli.re_filter.take();
    let selection = cli.tags_filter.take();
    let suite = World::cucumber().fail_on_skipped().with_cli(cli);
    let result =
        futures::executor::block_on(suite.filter_run(features, move |feature, rule, scenario| {
            let tags = feature
                .tags
                .iter()
                .chain(rule.into_iter().flat_map(|r| &r.tags))
                .chain(&scenario.tags);
            (cfg!(feature = "browser") || !tags.clone().any(|tag| tag == "browser"))
                && names.as_ref().is_none_or(|re| re.is_match(&scenario.name))
                && selection.as_ref().is_none_or(|expr| expr.eval(tags))
        }));
    assert!(!result.execution_has_failed(), "Cucumber scenarios failed");
    assert!(result.passed_steps() > 0, "No steps matched in {features}");
}
