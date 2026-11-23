use super::version::check_version;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    Blocked,
}

impl Status {
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Pass => 0,
            Self::Fail => 1,
            Self::Blocked => 2,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioResult {
    pub version: u32,
    pub scenario_id: String,
    pub status: Status,
    pub detail: Option<String>,
    pub failing_step: Option<String>,
    pub expected: Option<String>,
    pub actual: Option<String>,
}

impl ScenarioResult {
    pub fn validate_for(&self, scenario_id: &str) -> Result<(), String> {
        check_version("scenario result", self.version)?;
        if self.scenario_id != scenario_id {
            return Err(format!("result scenario ID must be {scenario_id:?}"));
        }
        if self.status == Status::Blocked
            && self
                .detail
                .as_deref()
                .is_none_or(|detail| detail.trim().is_empty())
        {
            return Err("blocked result requires detail".into());
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub commit: String,
    pub branch: Option<String>,
    pub clean: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cleanup {
    NotRequired,
    Passed,
    Failed,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunReport {
    pub version: u32,
    pub suite_id: String,
    pub profile_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_url: Option<String>,
    pub start_revision: Revision,
    pub end_revision: Revision,
    pub status: Status,
    pub runtime_error: Option<String>,
    pub cleanup: Cleanup,
    pub scenarios: Vec<ScenarioResult>,
}
