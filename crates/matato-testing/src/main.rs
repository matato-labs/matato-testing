mod cli_args;

use cli_args::{Command, ExecuteArgs};
use matato_testing::{
    describe,
    execution::{self, Bindings, ExecuteRequest, Selector},
};
use std::{env, path::Path, process::ExitCode};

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
        Command::Describe(id) => {
            print!("{}", describe::run(Path::new("."), id)?);
            Ok(0)
        }
        Command::Execute(args) => execute(args),
    }
}

fn execute(args: ExecuteArgs<'_>) -> Result<u8, &'static str> {
    let output = if let Some(digest) = args.baseline {
        execution::run_approved(Path::new("."), args.selector, digest, args.verbose)?
    } else {
        let request = ExecuteRequest {
            root: ".".into(),
            selector: Selector::parse(args.selector)?,
            bindings: Bindings {
                profile: args.profile.map(str::to_owned),
                url: args.url.map(str::to_owned),
                fixture: args.fixture.map(str::to_owned),
            },
        };
        execution::run_with_terminal(request, args.verbose)?
    };
    println!(
        "{}\n\n{}",
        output.summary.trim_end(),
        output.report.trim_end()
    );
    Ok(output.code)
}
