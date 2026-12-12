//! Argument parsing only. The services own selection and replay.

use matato_testing::{
    contract::{Bindings, Selector},
    describe,
};

const DESCRIBE: &str = "  matato-testing describe (--all | --id ID) [--scenarios]
  matato-testing describe --scenarios | --suites

  --all        Describe everything without connecting to a target.
  --id ID      Describe a named suite or a unique scenario.
  --scenarios  Print only scenario IDs, one per line.
  --suites     Print only named suite IDs, one per line.";
const EXECUTE: &str = "  matato-testing execute (--all | --id ID) [--origin ORIGIN | --local CONTAINER_ID] [--auth-origin ORIGIN] [--url URL] [--fixture ID] [--no-screenshots] [--verbose]

  --all                Run eligible suites in order. Excludes interactive browsers.
  --id ID              Run a named suite or a unique scenario.
  --origin ORIGIN      App origin for direct HTTP and existing-app browser suites.
  --local CONTAINER_ID  Deploy and replay inside a prepared Linux DevPod instead.
  --auth-origin ORIGIN HTTP login origin. Defaults to the app origin.
  --url, --fixture  Bind verified or managed suites.
  --no-screenshots     Skip browser screenshots for this run.
  --verbose            Include step results.

  Example: matato-testing execute --id web-settings --origin http://localhost:4001";
const REPORT: &str = "  matato-testing report\n\n  Write the offline suite run map to .matato-testing/results/run-map.html.";
pub const USAGE: &[&str] = &[DESCRIBE, EXECUTE, REPORT];

pub enum Command {
    Help(&'static [&'static str]),
    Describe(describe::Request),
    Execute(ExecuteArgs),
    Report,
}

pub struct ExecuteArgs {
    pub selector: Selector,
    pub bindings: Bindings,
    pub local: Option<String>,
    pub verbose: bool,
    pub screenshots: bool,
}

pub fn parse(args: &[&str]) -> Result<Command, &'static str> {
    match args {
        ["-h" | "--help"] => Ok(Command::Help(USAGE)),
        ["describe"] | ["describe", "-h" | "--help"] => Ok(Command::Help(&[DESCRIBE])),
        ["execute"] | ["execute", "-h" | "--help"] => Ok(Command::Help(&[EXECUTE])),
        ["report"] => Ok(Command::Report),
        ["report", "-h" | "--help"] => Ok(Command::Help(&[REPORT])),
        ["report", ..] => Err("unexpected report argument"),
        ["describe", "--suites"] => Ok(Command::Describe(describe::Request::Suites)),
        ["describe", flags @ ..] => describe(flags).map(Command::Describe),
        ["execute", flags @ ..] => execute(flags).map(Command::Execute),
        _ => Err("expected describe, execute, or report"),
    }
}

type Flags<'a, 'b> = std::iter::Copied<std::slice::Iter<'a, &'b str>>;

fn value<'a>(flags: &mut Flags<'_, 'a>) -> Result<&'a str, &'static str> {
    flags
        .next()
        .filter(|value| !value.is_empty() && !value.starts_with('-'))
        .ok_or("expected an option value")
}

fn select(
    flag: &str,
    flags: &mut Flags<'_, '_>,
    slot: &mut Option<Selector>,
) -> Result<(), &'static str> {
    if slot.is_some() {
        return Err("specify only one selector: --all or --id ID");
    }
    *slot = Some(match flag {
        "--all" => Selector::All,
        "--id" => Selector::id(value(flags)?)?,
        _ => return Err("expected --all or --id ID"),
    });
    Ok(())
}

fn describe(flags: &[&str]) -> Result<describe::Request, &'static str> {
    let mut selector = None;
    let mut scenarios = false;
    let mut flags = flags.iter().copied();
    while let Some(flag) = flags.next() {
        match flag {
            "--scenarios" if !scenarios => scenarios = true,
            "--id" | "--all" => select(flag, &mut flags, &mut selector)?,
            _ => return Err("unexpected describe argument"),
        }
    }
    if scenarios {
        Ok(describe::Request::Scenarios(
            selector.unwrap_or(Selector::All),
        ))
    } else {
        Ok(describe::Request::Details(
            selector.ok_or("expected --all or --id ID")?,
        ))
    }
}

fn validate_local(id: &str, bindings: &Bindings) -> Result<(), &'static str> {
    if !(12..=64).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("--local requires a Docker container ID (12 to 64 hex digits)");
    }
    if bindings.origin.is_some()
        || bindings.auth_origin.is_some()
        || bindings.url.is_some()
        || bindings.fixture.is_some()
    {
        return Err("--local cannot be combined with --origin, --auth-origin, --url or --fixture");
    }
    Ok(())
}

fn execute(flags: &[&str]) -> Result<ExecuteArgs, &'static str> {
    let mut selector = None;
    let mut bindings = Bindings::default();
    let mut local = None;
    let mut verbose = false;
    let mut screenshots = true;
    let mut flags = flags.iter().copied();
    while let Some(flag) = flags.next() {
        let slot = match flag {
            "--id" | "--all" => {
                select(flag, &mut flags, &mut selector)?;
                continue;
            }
            "--verbose" if !verbose => {
                verbose = true;
                continue;
            }
            "--no-screenshots" if screenshots => {
                screenshots = false;
                continue;
            }
            "--local" => &mut local,
            "--origin" => &mut bindings.origin,
            "--auth-origin" => &mut bindings.auth_origin,
            "--url" => &mut bindings.url,
            "--fixture" => &mut bindings.fixture,
            _ => return Err("unexpected execute argument"),
        };
        if slot.replace(value(&mut flags)?.to_owned()).is_some() {
            return Err("each binding option can appear only once");
        }
    }
    if let Some(id) = &local {
        validate_local(id, &bindings)?;
    }
    Ok(ExecuteArgs {
        local,
        selector: selector.ok_or("expected --all or --id ID")?,
        bindings,
        verbose,
        screenshots,
    })
}
