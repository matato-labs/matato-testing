mod cli_args;

use cli_args::{Command, ExecuteArgs, PlanInput};
use matato_testing::{
    execution::{self, Bindings, ExecuteRequest, Selector},
    planning::{self, PlanOutcome},
};
use std::{env, io, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let result = args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or("arguments must be UTF-8")
        .and_then(|args| cli_args::parse(&args))
        .and_then(dispatch);
    ExitCode::from(result.unwrap_or_else(|diagnostic| {
        eprintln!("{diagnostic}\n{}", cli_args::USAGE);
        3
    }))
}

fn dispatch(command: Command<'_>) -> Result<u8, &'static str> {
    match command {
        Command::Help => {
            println!("{}", cli_args::USAGE);
            Ok(0)
        }
        Command::Execute(args) => execute(args),
        Command::Plan { root, input } => plan(Path::new(root), input),
    }
}

fn execute(args: ExecuteArgs<'_>) -> Result<u8, &'static str> {
    let output = execution::run(ExecuteRequest {
        root: args.root.into(),
        selector: Selector::parse(args.selector)?,
        bindings: Bindings {
            profile: args.profile.map(str::to_owned),
            url: args.url.map(str::to_owned),
            fixture: args.fixture.map(str::to_owned),
        },
    })?;
    println!("{}", output.summary);
    println!("{}", output.report);
    Ok(output.code)
}

fn plan(root: &Path, input: PlanInput<'_>) -> Result<u8, &'static str> {
    let outcome = match input {
        PlanInput::Request(request) => {
            let adapter = env::var_os("MATATO_PLANNER");
            planning::plan(root, &request, adapter.as_deref().map(Path::new))?
        }
        PlanInput::DraftStdin => PlanOutcome::Pending(planning::stage(root, io::stdin().lock())?),
        PlanInput::Review(id) => planning::review(root, id)?,
    };
    Ok(match outcome {
        PlanOutcome::Pending(id) => {
            println!(
                "Pending approval. In a human-controlled terminal at the project root, run: matato-testing plan --review {id}"
            );
            2
        }
        PlanOutcome::MissingPlanner => {
            eprintln!(
                "Planning unavailable: configure MATATO_PLANNER with an absolute executable path."
            );
            2
        }
        PlanOutcome::Saved(id) => {
            println!("Saved approved suite: {id}");
            0
        }
    })
}
