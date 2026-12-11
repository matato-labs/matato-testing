mod cli_args;

use cli_args::{Command, ExecuteArgs};
use matato_testing::{
    describe,
    execution::{self, ExecuteRequest},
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
        eprintln!("{diagnostic}\nUsage:\n{}", cli_args::USAGE.join("\n"));
        3
    }))
}

fn dispatch(command: Command) -> Result<u8, &'static str> {
    match command {
        Command::Help(usage) => {
            println!("Usage:\n{}", usage.join("\n"));
            Ok(0)
        }
        Command::Describe(request) => {
            print!("{}", describe::run(Path::new("."), request)?);
            Ok(0)
        }
        Command::Report => {
            let path = report::map::generate(Path::new("."))?;
            println!("Suite run map: {}", path.display());
            Ok(0)
        }
        Command::Execute(args) => execute(args),
    }
}

fn execute(args: ExecuteArgs) -> Result<u8, &'static str> {
    if let Some(id) = &args.local {
        let mut local = std::process::Command::new("python3");
        local.args(["-I", "-c", include_str!("local.py"), id]);
        match &args.selector {
            matato_testing::contract::Selector::All => local.arg("--all"),
            matato_testing::contract::Selector::Id(id) => local.args(["--id", id]),
        };
        if args.verbose {
            local.arg("--verbose");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            eprintln!("Cannot start local replay: {}", local.exec());
        }
        return Err("--local requires Linux and Python 3");
    }
    let request = ExecuteRequest {
        root: ".".into(),
        selector: args.selector,
        bindings: args.bindings,
    };
    let first = AtomicBool::new(true);
    let output = execution::run_with_progress(request, args.verbose, |suite, scenario| {
        let mut stderr = io::stderr().lock();
        let row = report::terminal_progress(suite, scenario, first.swap(false, Ordering::Relaxed));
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
