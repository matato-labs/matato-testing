mod cli_args;

use cli_args::{Command, ExecuteArgs, PlanInput};
use matato_testing::{
    describe,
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
        Command::Describe { root, id } => {
            print!("{}", describe::run(Path::new(root), id)?);
            Ok(0)
        }
        Command::Execute(args) => execute(args),
        Command::Plan { root, input } => plan(Path::new(root), input),
    }
}

fn execute(args: ExecuteArgs<'_>) -> Result<u8, &'static str> {
    let request = ExecuteRequest {
        root: args.root.into(),
        selector: Selector::parse(args.selector)?,
        bindings: Bindings {
            profile: args.profile.map(str::to_owned),
            url: args.url.map(str::to_owned),
            fixture: args.fixture.map(str::to_owned),
        },
    };
    print_output(execution::run_with_terminal(request, args.verbose)?)
}

fn print_output(output: execution::Output) -> Result<u8, &'static str> {
    println!(
        "{}\n\n{}",
        output.summary.trim_end(),
        output.report.trim_end()
    );
    Ok(output.code)
}

fn plan(root: &Path, input: PlanInput<'_>) -> Result<u8, &'static str> {
    let outcome = match input {
        PlanInput::Request(request) => {
            let adapter = env::var_os("MATATO_PLANNER");
            planning::plan(root, &request, adapter.as_deref().map(Path::new))?
        }
        PlanInput::DraftStdin => PlanOutcome::Pending(planning::stage(root, io::stdin().lock())?),
        PlanInput::Verify { id, policy } => {
            return print_output(planning::verify(root, id, Path::new(policy))?);
        }
        PlanInput::Revise(id) => PlanOutcome::Pending(planning::revise(root, id)?),
    };
    Ok(match outcome {
        PlanOutcome::Pending(id) => {
            println!(
                "Staged draft: {id}\nNo replay or publication. Verification requires an independent operator fixture policy."
            );
            2
        }
        PlanOutcome::MissingPlanner => {
            eprintln!(
                "Planning unavailable: configure MATATO_PLANNER with an absolute executable path."
            );
            2
        }
    })
}
