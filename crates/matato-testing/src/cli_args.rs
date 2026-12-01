//! Argument parsing only. The services own selection and replay.

pub const USAGE: &str = "Usage:
  matato-testing describe <suite-or-scenario-id>
  matato-testing execute <id|'*'> [--profile <id>] [--url <base-url>] [--fixture <id>] [--verbose]
  matato-testing execute <suite-id> --approve-baseline <sha256> [--verbose]";

pub enum Command<'a> {
    Help,
    Describe(&'a str),
    Execute(ExecuteArgs<'a>),
}

pub struct ExecuteArgs<'a> {
    pub selector: &'a str,
    pub profile: Option<&'a str>,
    pub url: Option<&'a str>,
    pub fixture: Option<&'a str>,
    pub verbose: bool,
    pub baseline: Option<&'a str>,
}

pub fn parse<'a>(args: &[&'a str]) -> Result<Command<'a>, &'static str> {
    match args {
        ["-h" | "--help"] => Ok(Command::Help),
        ["describe", id] if !id.starts_with('-') => Ok(Command::Describe(id)),
        ["execute", selector, flags @ ..] if !selector.starts_with('-') => {
            execute(selector, flags).map(Command::Execute)
        }
        _ => Err("expected describe or execute"),
    }
}

fn execute<'a>(selector: &'a str, flags: &[&'a str]) -> Result<ExecuteArgs<'a>, &'static str> {
    let mut profile = None;
    let mut url = None;
    let mut fixture = None;
    let mut verbose = false;
    let mut baseline = None;
    let mut flags = flags.iter().copied();
    while let Some(flag) = flags.next() {
        if flag == "--verbose" {
            if std::mem::replace(&mut verbose, true) {
                return Err("--verbose can appear only once");
            }
            continue;
        }
        let slot = match flag {
            "--profile" => &mut profile,
            "--url" => &mut url,
            "--fixture" => &mut fixture,
            "--approve-baseline" => &mut baseline,
            _ => return Err("unexpected execute argument; quote '*' to pass a literal wildcard"),
        };
        let invalid = "each execute option requires one nonempty value and can appear only once";
        let value = flags
            .next()
            .filter(|value| !value.is_empty() && !value.starts_with("--"))
            .ok_or(invalid)?;
        if slot.replace(value).is_some() {
            return Err(invalid);
        }
    }
    if let Some(digest) = baseline {
        if selector == "*" || profile.is_some() || url.is_some() || fixture.is_some() {
            return Err("baseline approval requires one suite ID and no binding overrides");
        }
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err("baseline approval requires a lowercase SHA-256 digest");
        }
    }
    Ok(ExecuteArgs {
        selector,
        profile,
        url,
        fixture,
        verbose,
        baseline,
    })
}
