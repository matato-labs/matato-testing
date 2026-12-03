use super::{Kind, Selector, load, lookup, manifest_parts, project_root, validate_id};
use serde::Deserialize;
use std::path::Path;

pub(crate) struct Review {
    pub suite: String,
    pub origin: Option<url::Url>,
    pub scenarios: Vec<Scenario>,
}

#[derive(Deserialize)]
pub(crate) struct Scenario {
    pub id: String,
    pub description: Option<String>,
    #[serde(default)]
    pub steps: Vec<Step>,
    pub cleanup: Option<Step>,
}

#[derive(Deserialize)]
pub(crate) struct Step {
    pub id: String,
    pub description: Option<String>,
    #[serde(skip)]
    pub action: Option<&'static str>,
}

pub(crate) fn read(root: &Path, id: &str) -> Result<Review, &'static str> {
    validate_id(id).map_err(|_| "expected a suite or scenario ID")?;
    let root = project_root(root)?;
    let selected = lookup(&root, &Selector::Id(id.into()))?
        .pop()
        .ok_or("unknown suite or scenario ID")?;
    let (bytes, _) = load::manifest(&root, &selected.suite)?;
    let (_, kind, scenarios) = manifest_parts(&bytes, &selected.suite)?;
    let id = selected.scenario.as_deref();
    let mut origin = None;
    let scenarios = if kind == Kind::InteractiveBrowser {
        let suite = super::interactive::Suite::parse(&bytes, &selected.suite)?;
        if let super::interactive::Target::Existing(url) = suite.target {
            origin = Some(url);
        }
        suite
            .scenarios
            .into_iter()
            .filter(|scenario| id.is_none_or(|id| scenario.id == id))
            .map(Scenario::from)
            .collect()
    } else {
        scenarios
            .into_iter()
            .filter(|scenario| id.is_none_or(|id| scenario["id"].as_str() == Some(id)))
            .map(|scenario| decode(kind, scenario))
            .collect::<Result<Vec<_>, _>>()?
    };
    if scenarios.is_empty() {
        return Err("no matching scenarios in suite");
    }
    Ok(Review {
        suite: selected.suite,
        origin,
        scenarios,
    })
}

impl From<super::interactive::Scenario> for Scenario {
    fn from(scenario: super::interactive::Scenario) -> Self {
        Self {
            id: scenario.id,
            description: scenario.description,
            steps: scenario
                .steps
                .into_iter()
                .map(|step| Step {
                    id: step.id,
                    description: step.description,
                    action: Some(step.action.label()),
                })
                .collect(),
            cleanup: None,
        }
    }
}

fn decode(kind: Kind, value: serde_json::Value) -> Result<Scenario, &'static str> {
    let mut scenario: Scenario =
        serde_json::from_value(value).map_err(|_| "invalid scenario description or step")?;
    validate_id(&scenario.id).map_err(|_| "invalid scenario ID")?;
    for step in scenario.steps.iter().chain(&scenario.cleanup) {
        validate_id(&step.id).map_err(|_| "invalid step ID")?;
    }
    if kind == Kind::Command && scenario.steps.is_empty() {
        scenario.steps.push(Step {
            id: "replay".into(),
            description: None,
            action: None,
        });
    }
    Ok(scenario)
}
