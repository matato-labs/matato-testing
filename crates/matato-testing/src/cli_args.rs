//! Argument parsing only. The services own selection, verification and replay.

pub const USAGE: &str = "Usage:
  matato-testing plan [--root <git-root>] <request...>
  matato-testing plan [--root <git-root>] --draft-stdin
  matato-testing plan [--root <git-root>] --verify <draft-id> --fixture-policy <file>
  matato-testing plan [--root <git-root>] --revise <draft-id>
  matato-testing describe <suite-or-scenario-id> [--root <git-root>]
  matato-testing execute <id|'*'> [--root <git-root>] [--profile <id>] [--url <base-url>] [--fixture <id>] [--verbose]";

pub enum Command<'a> {
    Help,
    Plan { root: &'a str, input: PlanInput<'a> },
    Describe { root: &'a str, id: &'a str },
    Execute(ExecuteArgs<'a>),
}

pub enum PlanInput<'a> {
    Request(String),
    DraftStdin,
    Verify { id: &'a str, policy: &'a str },
    Revise(&'a str),
}

pub struct ExecuteArgs<'a> {
    pub root: &'a str,
    pub selector: &'a str,
    pub profile: Option<&'a str>,
    pub url: Option<&'a str>,
    pub fixture: Option<&'a str>,
    pub verbose: bool,
}

pub fn parse<'a>(args: &[&'a str]) -> Result<Command<'a>, &'static str> {
    match args {
        ["-h" | "--help"] => Ok(Command::Help),
        ["plan", args @ ..] => plan(args),
        ["describe", id, flags @ ..] if !id.starts_with('-') => describe(id, flags),
        ["execute", selector, flags @ ..] if !selector.starts_with('-') => {
            execute(selector, flags).map(Command::Execute)
        }
        _ => Err("expected plan, describe, or execute"),
    }
}

fn describe<'a>(id: &'a str, flags: &[&'a str]) -> Result<Command<'a>, &'static str> {
    let root = match flags {
        [] => ".",
        ["--root", root] if !root.is_empty() && !root.starts_with("--") => *root,
        _ => return Err("describe accepts one ID and an optional --root"),
    };
    Ok(Command::Describe { root, id })
}

fn plan<'a>(args: &[&'a str]) -> Result<Command<'a>, &'static str> {
    let (root, args) = match args {
        ["--root", root, rest @ ..] if !root.is_empty() && !root.starts_with("--") => (*root, rest),
        _ => (".", args),
    };
    let input = match args {
        ["--draft-stdin"] => PlanInput::DraftStdin,
        ["--verify", id, "--fixture-policy", policy]
            if !id.starts_with('-') && !policy.is_empty() && !policy.starts_with('-') =>
        {
            PlanInput::Verify { id, policy }
        }
        ["--revise", id] if !id.starts_with('-') => PlanInput::Revise(id),
        ["--", words @ ..] => request(words)?,
        [first, ..] if !first.starts_with('-') => request(args)?,
        _ => {
            return Err(
                "expected a planning request, --draft-stdin, --verify with --fixture-policy, or --revise",
            );
        }
    };
    Ok(Command::Plan { root, input })
}

fn request<'a>(words: &[&str]) -> Result<PlanInput<'a>, &'static str> {
    let request = words.join(" ");
    if request.trim().is_empty() {
        return Err("planning request must not be blank");
    }
    Ok(PlanInput::Request(request))
}

fn execute<'a>(selector: &'a str, flags: &[&'a str]) -> Result<ExecuteArgs<'a>, &'static str> {
    let mut root = None;
    let mut profile = None;
    let mut url = None;
    let mut fixture = None;
    let mut verbose = false;
    let mut flags = flags.iter().copied();
    while let Some(flag) = flags.next() {
        if flag == "--verbose" {
            if std::mem::replace(&mut verbose, true) {
                return Err("--verbose can appear only once");
            }
            continue;
        }
        let slot = match flag {
            "--root" => &mut root,
            "--profile" => &mut profile,
            "--url" => &mut url,
            "--fixture" => &mut fixture,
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
    Ok(ExecuteArgs {
        root: root.unwrap_or("."),
        selector,
        profile,
        url,
        fixture,
        verbose,
    })
}
