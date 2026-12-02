use super::{
    Captures, Issue, Observation, auth, classify, execute_inner, precondition_issue, step_evidence,
};
use crate::{
    contract::http::{Repeat, Step},
    evidence::{Diagnostic, Evidence, Phase, StepEvidence, StepKey, StepStatus},
    parallel::{self, RunMode},
    runtime,
};
use std::time::{Duration, Instant};

pub(super) fn not_run(
    evidence: &mut Evidence,
    key: StepKey,
    phase: Phase,
    repeat: Option<&Repeat>,
) {
    if let Some(repeat) = repeat {
        for iteration in 1..=repeat.count {
            evidence.record(StepEvidence::not_run(iteration_key(&key, iteration), phase));
        }
    } else {
        evidence.record(StepEvidence::not_run(key, phase));
    }
}

pub(super) fn run(
    (step, repeat): (&Step, &Repeat),
    auth: &auth::Context<'_>,
    captured: &Captures,
    (key, phase): (StepKey, Phase),
    evidence: &mut Evidence,
) -> Option<(Issue, StepStatus)> {
    let run = |iteration| {
        let started = Instant::now();
        let key = iteration_key(&key, iteration);
        if runtime::is_cancelled() {
            return (
                Err(Issue::blocked(Diagnostic::Cancelled)),
                StepEvidence::not_run(key, phase),
            );
        }
        let mut observation = Observation::default();
        let result = execute_inner(
            step,
            auth,
            captured,
            &mut observation,
            Duration::from_millis(step.timeout_ms),
        )
        .map_err(|issue| precondition_issue(step, issue));
        let status = classify(step.precondition, &result);
        let row = step_evidence(
            key,
            phase,
            started,
            status,
            (&result, observation.payload()),
        );
        (result, row)
    };

    let mut failure = None;
    let mut record = |(result, row): (Result<(), Issue>, StepEvidence)| {
        let status = if row.status == StepStatus::NotRun {
            StepStatus::Blocked
        } else {
            row.status
        };
        evidence.record(row);
        if let Err(issue) = result
            && (failure.is_none()
                || (status == StepStatus::Blocked
                    && matches!(failure, Some((_, StepStatus::Fail)))))
        {
            failure = Some((issue, status));
        }
    };
    let iterations = 1..=repeat.count;
    match repeat.mode {
        RunMode::Sequential => iterations.map(run).for_each(record),
        RunMode::Parallel => {
            for (index, attempt) in parallel::map(iterations, run).into_iter().enumerate() {
                record(attempt.unwrap_or_else(|_| {
                    let result = Err(Issue::blocked(Diagnostic::SupervisionFailed));
                    let row = step_evidence(
                        iteration_key(&key, index + 1),
                        phase,
                        Instant::now(),
                        StepStatus::Blocked,
                        (&result, Observation::default().payload()),
                    );
                    (result, row)
                }));
            }
        }
    }
    failure
}

fn iteration_key(key: &StepKey, iteration: usize) -> StepKey {
    StepKey {
        iteration: Some(iteration),
        ..key.clone()
    }
}
