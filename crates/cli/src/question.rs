use ievolve_core::RunError;
use ievolve_runtime::{CloudAccess, DEFAULT_LIMITS, PermissionMode, SessionOptions};
use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::Path,
};

pub(super) struct SessionId<'a>(&'a str);

impl<'a> SessionId<'a> {
    pub(super) fn parse(value: &'a OsStr) -> Result<Self, Box<dyn Error>> {
        let id = value.to_str().ok_or("Invalid session ID")?;
        if id.len() != 32 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("Invalid session ID".into());
        }
        Ok(Self(id))
    }
}

// Replay the exact outgoing JSON, including whitespace and number spellings.
fn write_requests(mut out: impl Write, requests: &[Vec<u8>]) -> io::Result<()> {
    for request in requests {
        out.write_all(request)?;
        out.write_all(b"\n")?;
    }
    out.flush()
}

pub(super) fn watch(id: SessionId<'_>) -> Result<(), Box<dyn Error>> {
    let project = env::current_dir()?.canonicalize()?;
    let requests = CloudAccess::system()?.watch(&project, id.0)?;
    Ok(write_requests(io::stdout().lock(), &requests)?)
}

pub(super) fn undo(id: SessionId<'_>, value: &OsStr) -> Result<(), Box<dyn Error>> {
    let message = value
        .to_str()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .ok_or("Invalid message number")?;
    CloudAccess::system()?.undo(&env::current_dir()?.canonicalize()?, id.0, message)?;
    println!("Restored the project and conversation to before message {message}.");
    Ok(())
}

fn micros(text: &str) -> Option<u64> {
    let (whole, fractional) = match text.split_once('.') {
        Some((_, "")) => return None,
        Some(pair) => pair,
        None => (text, ""),
    };
    if fractional.len() > 6
        || !whole
            .bytes()
            .chain(fractional.bytes())
            .all(|v| v.is_ascii_digit())
    {
        return None;
    }
    let fraction = format!("{fractional:0<6}").parse::<u64>().ok()?;
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(fraction)
        .filter(|n| *n > 0)
}

fn parse<'a>(
    id: Option<&'a str>,
    args: &'a [OsString],
) -> Result<(&'a str, SessionOptions<'a>), Box<dyn Error>> {
    let (goal, flags) = args.split_last().ok_or(super::USAGE)?;
    let goal = goal
        .to_str()
        .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
        .ok_or(super::USAGE)?;
    let mut flags = flags.iter();
    let mut limits = DEFAULT_LIMITS;
    let mut record = None;
    let mut dollars = false;
    let mut turns = false;
    let mut mode = None;
    let mut plan = false;
    let mut approve_plan = false;
    let mut legacy = false;
    let mut denied = vec![];
    while let Some(flag) = flags.next() {
        match flag.to_str() {
            Some("--mode") if mode.is_none() => {
                mode = Some(match flags.next().and_then(|s| s.to_str()) {
                    Some("read-only") => PermissionMode::ReadOnly,
                    Some("ask") => PermissionMode::Ask,
                    Some("auto") => PermissionMode::Auto,
                    _ => return Err(super::USAGE.into()),
                });
            }
            Some("--sandbox") if mode.is_none() => {
                legacy = true;
                mode = Some(PermissionMode::Auto);
            }
            Some("--deny-write") => {
                let path = Path::new(flags.next().ok_or(super::USAGE)?);
                if path.as_os_str().is_empty()
                    || path.to_str().is_none_or(|s| s.starts_with("--"))
                    || !path.components().all(|c| {
                        matches!(
                            c,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
                {
                    return Err(super::USAGE.into());
                }
                denied.push(path.to_owned());
            }
            Some("--plan") if !plan && !approve_plan => plan = true,
            Some("--approve-plan") if id.is_some() && !plan && !approve_plan => approve_plan = true,
            Some("--max-usd") if !dollars => {
                dollars = true;
                limits.usd_micros = flags
                    .next()
                    .and_then(|s| s.to_str())
                    .and_then(micros)
                    .ok_or("Invalid limit in USD")?;
            }
            Some("--max-turns") if !turns => {
                turns = true;
                limits.turns = flags
                    .next()
                    .and_then(|s| s.to_str())
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or("Invalid limit on turns")?;
            }
            Some("--record") if cfg!(feature = "live") && record.is_none() => {
                record = Some(Path::new(flags.next().ok_or(super::USAGE)?))
            }
            _ => return Err(super::USAGE.into()),
        }
    }
    let mode = mode.unwrap_or(if plan {
        PermissionMode::Auto
    } else if approve_plan {
        PermissionMode::Ask
    } else {
        PermissionMode::ReadOnly
    });
    if approve_plan && mode == PermissionMode::ReadOnly {
        return Err(super::USAGE.into());
    }
    let writes = if !legacy && mode != PermissionMode::ReadOnly {
        ievolve_runtime::Writes::Project { denied }
    } else if denied.is_empty() {
        ievolve_runtime::Writes::Disabled
    } else {
        return Err(super::USAGE.into());
    };
    Ok((
        goal,
        SessionOptions {
            id,
            writes,
            limits,
            record,
            mode,
            plan,
            approve_plan,
            user: super::interactive::user(),
        },
    ))
}

pub(super) async fn run(
    id: Option<SessionId<'_>>,
    args: &[OsString],
) -> Result<(), Box<dyn Error>> {
    let (goal, options) = parse(id.map(|id| id.0), args)?;
    let project = env::current_dir()?.canonicalize()?;
    if let Some(output) = options.record
        && (!output.is_absolute()
            || output.try_exists()?
            || output
                .parent()
                .ok_or("Invalid recording path")?
                .canonicalize()?
                .starts_with(&project))
    {
        return Err("Use a new recording path outside the example project.".into());
    }
    let result = CloudAccess::system()?
        .run(&project, goal, options, |event| {
            let mut out = io::stdout().lock();
            let write = || RunError {
                code: "output_failed".into(),
            };
            serde_json::to_writer(&mut out, &event).map_err(|_| write())?;
            out.write_all(b"\n")
                .and_then(|()| out.flush())
                .map_err(|_| write())
        })
        .await;
    if let Err(err) = &result
        && err.code == "project_consent_required"
    {
        eprintln!("Run ievolve egress allow openai in the project first.");
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_defaults_and_overrides() -> Result<(), Box<dyn Error>> {
        use PermissionMode::*;
        for (id, flags, mode, plan, approval) in [
            (None, &[][..], ReadOnly, false, false),
            (None, &["--mode", "read-only"], ReadOnly, false, false),
            (None, &["--sandbox"], Auto, false, false),
            (None, &["--plan"], Auto, true, false),
            (None, &["--mode", "ask", "--plan"], Ask, true, false),
            (
                None,
                &["--plan", "--mode", "read-only"],
                ReadOnly,
                true,
                false,
            ),
            (Some("session"), &["--approve-plan"], Ask, false, true),
            (
                Some("session"),
                &["--mode", "auto", "--approve-plan"],
                Auto,
                false,
                true,
            ),
        ] {
            let args: Vec<_> = flags
                .iter()
                .copied()
                .chain(["goal"])
                .map(OsString::from)
                .collect();
            let (goal, opts) = parse(id, &args)?;
            assert_eq!(goal, "goal");
            assert_eq!(
                (opts.mode, opts.plan, opts.approve_plan),
                (mode, plan, approval)
            );
        }
        Ok(())
    }

    #[test]
    fn project_writes_require_an_explicit_mode() -> Result<(), Box<dyn Error>> {
        for flags in [vec![], vec!["--sandbox"], vec!["--mode", "read-only"]] {
            let args: Vec<_> = flags
                .into_iter()
                .chain(["goal"])
                .map(OsString::from)
                .collect();
            assert!(matches!(
                parse(None, &args)?.1.writes,
                ievolve_runtime::Writes::Disabled
            ));
        }
        let args: Vec<_> = ["--mode", "auto", "--deny-write", "deploy", "goal"]
            .into_iter()
            .map(OsString::from)
            .collect();
        assert!(
            matches!(parse(None,&args)?.1.writes,ievolve_runtime::Writes::Project{denied} if denied==[Path::new("deploy")])
        );
        Ok(())
    }
    #[test]
    fn ambiguous_permissions_are_rejected() {
        for flags in [
            &["--mode", "unsafe"][..],
            &["--mode", "ask", "--mode", "auto"],
            &["--sandbox", "--mode", "read-only"],
            &["--mode", "ask", "--sandbox"],
            &["--sandbox", "--sandbox"],
            &["--plan", "--plan"],
            &["--plan", "--approve-plan"],
            &["--approve-plan", "--approve-plan"],
            &["--approve-plan", "--mode", "read-only"],
        ] {
            let args: Vec<_> = flags
                .iter()
                .copied()
                .chain(["goal"])
                .map(OsString::from)
                .collect();
            assert!(parse(Some("session"), &args).is_err(), "{flags:?}");
        }
        assert!(parse(None, &["--approve-plan".into(), "goal".into()]).is_err());
        assert!(parse(Some("session"), &["--approve-plan".into()]).is_err());
    }
    #[test]
    fn watch_preserves_body_bytes_and_adds_only_a_line_separator() -> io::Result<()> {
        let first = br#"{"n": 1.2300, "input":"a\nb"}"#.to_vec();
        let second = r#"{"z":"文档","a":0}"#.as_bytes().to_vec();
        let mut bytes = Vec::new();
        write_requests(&mut bytes, &[first.clone(), second.clone()])?;
        assert_eq!(bytes, [&first[..], b"\n", &second, b"\n"].concat());
        Ok(())
    }

    #[test]
    fn decimal_dollars_are_exact() {
        for (s, n) in [
            ("0.000001", 1),
            ("0.010", 10_000),
            ("3", 3_000_000),
            ("0.99", 990_000),
        ] {
            assert_eq!(micros(s), Some(n));
        }
        for bad in [
            "",
            "+2",
            "-3",
            "0",
            "1.",
            "2.0000001",
            "2e6",
            ".1",
            "18446744073709.551616",
        ] {
            assert_eq!(micros(bad), None);
        }
    }
}
