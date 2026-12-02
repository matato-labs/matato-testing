mod cli_args;

use cli_args::{Command, ExecuteArgs};
use matato_testing::{
    describe,
    execution::{self, Bindings, ExecuteRequest, Selector},
    report,
};
use std::{
    env,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
};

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
    let request = ExecuteRequest {
        root: ".".into(),
        selector: Selector::parse(args.selector)?,
        bindings: Bindings {
            profile: args.profile.map(str::to_owned),
            url: args.url.map(str::to_owned),
            fixture: args.fixture.map(str::to_owned),
        },
    };
    let first = AtomicBool::new(true);
    let output =
        execution::run_with_progress(request, args.verbose, args.mode, |suite, scenario| {
            let mut stderr = io::stderr().lock();
            let row =
                report::terminal_progress(suite, scenario, first.swap(false, Ordering::Relaxed));
            let _ = stderr.write_all(row.as_bytes());
            let _ = stderr.flush();
        })?;
    if !first.load(Ordering::Relaxed) {
        let _ = writeln!(io::stderr());
    }
    println!(
        "{}\n\n{}",
        output.summary.trim_end(),
        output.report.trim_end()
    );
    Ok(output.code)
}
