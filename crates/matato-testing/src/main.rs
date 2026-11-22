use matato_testing::contract;
use std::{env, path::Path, process::ExitCode};

const USAGE: &str = "Usage:
  matato-testing validate <root> <suite-id> <profile-id>
  matato-testing run <root> <suite-id> <profile-id>
  matato-testing publish-baseline <root> <suite-id>";

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let args = args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>();
    match cli(args.as_deref().unwrap_or_default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(3)
        }
    }
}

fn cli(args: &[&str]) -> Result<(), String> {
    match args {
        ["--help" | "-h"] => println!("{USAGE}"),
        [action @ ("validate" | "run"), root, suite, profile] => {
            contract::load(Path::new(root), suite, profile)?;
            if *action == "run" {
                return Err("run is not implemented in Wave 0".into());
            }
            println!("valid: {suite} ({profile})");
        }
        ["publish-baseline", _, suite] => {
            contract::validate_id(suite)?;
            return Err("publish-baseline is not implemented in Wave 0".into());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
