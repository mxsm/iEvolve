use ievolve_core::{Check, RunError};
use ievolve_runtime::{
    Action, CloudAccess, DEFAULT_LIMITS, PermissionMode, Selection, SessionOptions, Update,
};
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

fn parse_events(args: &[OsString]) -> Result<(SessionId<'_>, u64), Box<dyn Error>> {
    let [json, id, after, value] = args else {
        return Err(super::USAGE.into());
    };
    if json != "--json" || after != "--after" {
        return Err(super::USAGE.into());
    }
    Ok((
        SessionId::parse(id)?,
        unsigned(value).ok_or("Invalid event sequence")?,
    ))
}

enum Output {
    Event,
    Numbered,
}

fn write_update(mut out: impl Write, update: &Update, format: Output) -> Result<(), RunError> {
    let failed = || RunError {
        code: "output_failed".into(),
    };
    match format {
        Output::Event => serde_json::to_writer(&mut out, &update.event),
        Output::Numbered => serde_json::to_writer(&mut out, update),
    }
    .map_err(|_| failed())?;
    out.write_all(b"\n")
        .and_then(|()| out.flush())
        .map_err(|_| failed())
}

pub(super) fn events(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let (id, after) = parse_events(args)?;
    let project = env::current_dir()?.canonicalize()?;
    let updates = CloudAccess::system()?.events(&project, id.0, after)?;
    let mut out = io::stdout().lock();
    for update in updates {
        write_update(&mut out, &update, Output::Numbered)?;
    }
    Ok(())
}

pub(super) async fn undo(id: SessionId<'_>, value: &OsStr) -> Result<(), Box<dyn Error>> {
    let message = value
        .to_str()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .ok_or("Invalid message number")?;
    let project = env::current_dir()?.canonicalize()?;
    CloudAccess::system()?
        .act(&project, Action::Undo { id: id.0, message }, |_| Ok(()))
        .await?;
    println!("Restored the project and conversation to before message {message}.");
    Ok(())
}

pub(super) fn micros(text: &str) -> Option<u64> {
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

fn unsigned(value: &OsStr) -> Option<u64> {
    let text = value.to_str()?;
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn count(value: Option<&OsString>) -> Option<u64> {
    unsigned(value?).filter(|n| *n > 0)
}

fn check_field(value: &str, limit: usize) -> bool {
    value.len() <= limit && !value.trim().is_empty() && !value.chars().any(char::is_control)
}

#[derive(Default)]
pub(super) struct ModelFlags<'a> {
    model: Option<&'a str>,
    effort: Option<&'a str>,
}

impl<'a> ModelFlags<'a> {
    pub(super) fn set(&mut self, flag: &str, value: &'a OsStr) -> Result<(), Box<dyn Error>> {
        let slot = match flag {
            "--model" if self.model.is_none() => &mut self.model,
            "--effort" if self.effort.is_none() => &mut self.effort,
            _ => return Err(super::USAGE.into()),
        };
        *slot = Some(
            value
                .to_str()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or(super::USAGE)?,
        );
        Ok(())
    }

    pub(super) fn resolve(
        self,
        current: impl FnOnce() -> Result<Selection, RunError>,
    ) -> Result<Option<Selection>, RunError> {
        match (self.model, self.effort) {
            (None, None) => Ok(None),
            (Some(model), effort) => ievolve_runtime::select(model, effort).map(Some),
            (None, effort) => ievolve_runtime::select(&current()?.model, effort).map(Some),
        }
    }

    fn with_defaults<'b>(
        self,
        prefs: &'b ievolve_runtime::desktop::UserPreferences,
        resume: bool,
    ) -> ModelFlags<'b>
    where
        'a: 'b,
    {
        if resume || self.model.is_some() {
            return self;
        }
        ModelFlags {
            model: Some(&prefs.model),
            effort: self.effort.or(Some(&prefs.effort)),
        }
    }

    fn selection(
        self,
        client: &CloudAccess,
        project: &Path,
        id: Option<&str>,
    ) -> Result<Option<Selection>, RunError> {
        self.resolve(|| match id {
            Some(id) => client.session_model(project, id),
            None => Ok(Selection::default()),
        })
        .inspect_err(|e| {
            if let Some(hint) = ievolve_runtime::model_hint(&e.code) {
                eprintln!("{hint}");
            }
        })
    }
}

#[derive(Default)]
struct RunFlags<'a> {
    model: ModelFlags<'a>,
    without_packs: bool,
}

type Parsed<'a> = (&'a str, SessionOptions<'a>, RunFlags<'a>);

fn is_review(goal: &str) -> bool {
    goal.split_whitespace().next() == Some("/review")
}

fn parse<'a>(id: Option<&'a str>, args: &'a [OsString]) -> Result<Parsed<'a>, Box<dyn Error>> {
    let (goal, flags) = args.split_last().ok_or(super::USAGE)?;
    let goal = goal
        .to_str()
        .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
        .ok_or(super::USAGE)?;
    let mut flags = flags.iter();
    let mut run = RunFlags::default();
    let mut limits = DEFAULT_LIMITS;
    let mut record = None;
    let mut dollars = false;
    let mut turns = false;
    let mut seconds = false;
    let mut tokens = false;
    let mut checks = Vec::new();
    let mut remove_checks = Vec::new();
    let mut mode = None;
    let mut plan = false;
    let mut approve_plan = false;
    let mut legacy = false;
    let mut denied = vec![];
    while let Some(flag) = flags.next() {
        match flag.to_str() {
            Some(name @ ("--model" | "--effort")) => {
                run.model.set(name, flags.next().ok_or(super::USAGE)?)?;
            }
            Some("--without-packs") if !run.without_packs && !is_review(goal) => {
                run.without_packs = true;
            }
            Some("--mode") if mode.is_none() => {
                mode = Some(parse_mode(flags.next().ok_or(super::USAGE)?)?);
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
            Some("--check") if checks.len() < 64 => {
                let (requirement, command) = flags
                    .next()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.split_once('='))
                    .filter(|(name, cmd)| check_field(name, 512) && check_field(cmd, 4096))
                    .ok_or(super::USAGE)?;
                checks.push(Check {
                    requirement: requirement.into(),
                    command: command.into(),
                });
            }
            Some("--remove-check") if remove_checks.len() < 64 => {
                let name = flags
                    .next()
                    .and_then(|s| s.to_str())
                    .filter(|name| !name.starts_with("--") && check_field(name, 512))
                    .ok_or(super::USAGE)?;
                remove_checks.push(name.to_owned());
            }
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
                limits.turns = count(flags.next())
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("Invalid limit on turns")?;
            }
            Some("--max-seconds") if !seconds => {
                seconds = true;
                limits.seconds = count(flags.next()).ok_or("Invalid limit on seconds")?;
            }
            Some("--max-tokens") if !tokens => {
                tokens = true;
                limits.tokens = count(flags.next()).ok_or("Invalid limit on tokens")?;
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
            checks,
            remove_checks,
            limits,
            record,
            mode,
            plan,
            approve_plan,
            user: super::interactive::user(),
        },
        run,
    ))
}

fn project_client(
    root: Option<&Path>,
) -> Result<(std::path::PathBuf, CloudAccess), Box<dyn Error>> {
    let current = env::current_dir()?.canonicalize()?;
    let root = root.unwrap_or(&current).canonicalize()?;
    let relative = current
        .strip_prefix(&root)
        .map_err(|_| "invalid_project_folder")?;
    let client = CloudAccess::system()?.in_folder(relative.to_owned());
    Ok((root, client))
}

pub(super) fn tui(root: Option<&Path>, args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let (project, client) = project_client(root)?;
    let (mut options, model) = parse_tui(project, args)?;
    let prefs = client.preferences()?;
    apply_display(&mut options, args, &prefs);
    options.selection = model
        .with_defaults(&prefs, options.id.is_some())
        .selection(&client, &options.project, options.id.as_deref())?;
    ievolve_tui::open(client, options)
}

fn apply_display(
    options: &mut ievolve_tui::Options,
    args: &[OsString],
    prefs: &ievolve_runtime::desktop::UserPreferences,
) {
    let supplied = |flag: &str| args.as_chunks::<2>().0.iter().any(|pair| pair[0] == flag);
    if !supplied("--theme") && prefs.theme == "dark" {
        options.display.theme = ievolve_tui::Theme::Dark;
    }
    if !supplied("--motion") && prefs.reduce_motion {
        options.display.motion = ievolve_tui::Motion::Off;
    }
    if !supplied("--mode")
        && options.id.is_none()
        && matches!(prefs.mode, ievolve_runtime::desktop::GrantMode::Each)
    {
        options.mode = PermissionMode::Ask;
    }
    options.limits.usd_micros = prefs.cap(options.limits.usd_micros);
}

fn parse_tui(
    project: std::path::PathBuf,
    args: &[OsString],
) -> Result<(ievolve_tui::Options, ModelFlags<'_>), Box<dyn Error>> {
    use ievolve_tui::{Language, Motion, Theme};
    let (mut language, mut theme, mut motion) = (None, None, None);
    let mut options = ievolve_tui::Options {
        display: Default::default(),
        project,
        id: None,
        selection: None,
        mode: PermissionMode::ReadOnly,
        limits: DEFAULT_LIMITS,
        record: None,
    };
    let (flags, extra) = args.as_chunks::<2>();
    if !extra.is_empty() {
        return Err(super::USAGE.into());
    }
    let mut mode = false;
    let mut model = ModelFlags::default();
    let mut dollars = false;
    for pair in flags {
        let value = &pair[1];
        match pair[0].to_str() {
            Some(name @ ("--model" | "--effort")) => model.set(name, value)?,
            Some("--lang") if language.is_none() => {
                language = Some(
                    value
                        .to_str()
                        .and_then(Language::parse)
                        .ok_or(super::USAGE)?,
                );
            }
            Some("--theme") if theme.is_none() => {
                theme = Some(match value.to_str() {
                    Some("terminal") => Theme::Terminal,
                    Some("dark") => Theme::Dark,
                    Some("mono") => Theme::Mono,
                    _ => return Err(super::USAGE.into()),
                })
            }
            Some("--motion") if motion.is_none() => {
                motion = Some(match value.to_str() {
                    Some("full") => Motion::Full,
                    Some("off") => Motion::Off,
                    _ => return Err(super::USAGE.into()),
                })
            }
            Some("--session") if options.id.is_none() => {
                options.id = Some(SessionId::parse(value)?.0.into())
            }
            Some("--mode") if !mode => {
                mode = true;
                options.mode = parse_mode(value)?;
            }
            Some("--max-usd") if !dollars => {
                options.limits.usd_micros = value
                    .to_str()
                    .and_then(micros)
                    .ok_or("Invalid limit in USD")?;
                dollars = true;
            }
            Some("--record") if cfg!(feature = "live") && options.record.is_none() => {
                let output = Path::new(value);
                validate_record(output, &options.project)?;
                options.record = Some(output.to_owned());
            }
            _ => return Err(super::USAGE.into()),
        }
    }
    options.display = ievolve_tui::DisplayOptions {
        language: language.unwrap_or_default(),
        theme: theme.unwrap_or_default(),
        motion: motion.unwrap_or_default(),
    };
    Ok((options, model))
}

fn parse_mode(value: &OsStr) -> Result<PermissionMode, Box<dyn Error>> {
    match value.to_str() {
        Some("read-only") => Ok(PermissionMode::ReadOnly),
        Some("ask") => Ok(PermissionMode::Ask),
        Some("auto") => Ok(PermissionMode::Auto),
        _ => Err(super::USAGE.into()),
    }
}

pub(super) fn validate_record(output: &Path, project: &Path) -> Result<(), Box<dyn Error>> {
    if !output.is_absolute()
        || output.try_exists()?
        || output
            .parent()
            .ok_or("Invalid recording path")?
            .canonicalize()?
            .starts_with(project)
    {
        return Err("Use a new recording path outside the example project.".into());
    }
    Ok(())
}

fn action<'a>(goal: &'a str, options: SessionOptions<'a>) -> Result<Action<'a>, Box<dyn Error>> {
    if !is_review(goal) {
        return Ok(Action::Run { goal, options });
    }
    if options.id.is_some()
        || options.mode != PermissionMode::ReadOnly
        || options.plan
        || options.approve_plan
        || !options.checks.is_empty()
        || !options.remove_checks.is_empty()
    {
        return Err(super::USAGE.into());
    }
    Ok(Action::Review {
        target: ievolve_runtime::ReviewTarget::parse(goal).map_err(|_| super::USAGE)?,
        limits: options.limits,
        record: options.record,
    })
}

pub(super) async fn run(
    root: Option<&Path>,
    id: Option<SessionId<'_>>,
    args: &[OsString],
) -> Result<(), Box<dyn Error>> {
    let id = id.map(|id| id.0);
    let (goal, mut options, flags) = parse(id, args)?;
    let (project, mut client) = project_client(root)?;
    let prefs = client.preferences()?;
    options.limits.usd_micros = prefs.cap(options.limits.usd_micros);
    let record = options.record;
    let request = action(goal, options)?;
    if let Some(selection) = flags
        .model
        .with_defaults(&prefs, id.is_some())
        .selection(&client, &project, id)?
    {
        client = client.with_model(selection);
    }
    if let Some(output) = record {
        validate_record(output, &project)?;
    }
    let mut control = ievolve_runtime::Control::default();
    if flags.without_packs {
        control = control.without_packs();
    }
    let mut opened = false;
    let result = client
        .act_controlled(&project, request, control, |update| {
            // Only a foreground terminal request with a committed update
            // belongs in recent projects. Catalog failures cannot fail a run.
            if !opened {
                opened = true;
                let _ = client.remember_project(&project);
            }
            write_update(io::stdout().lock(), &update, Output::Event)
        })
        .await;
    if let Err(err) = &result {
        if err.code == "project_consent_required" {
            eprintln!("Run ievolve egress allow openai in the project first.");
        } else if let Some(hint) = ievolve_runtime::model_hint(&err.code) {
            eprintln!("{hint}");
        }
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn display_flags_are_local_to_the_terminal() -> Result<(), Box<dyn std::error::Error>> {
        use ievolve_tui::{Language, Motion, Theme};
        let (defaults, _) = parse_tui(".".into(), &[])?;
        assert_eq!(defaults.display, Default::default());
        assert!(matches!(defaults.mode, PermissionMode::ReadOnly));
        let flags = ["--lang", "zh-CN", "--theme", "dark", "--motion", "off"].map(OsString::from);
        let (options, _) = parse_tui(".".into(), &flags)?;
        assert_eq!(options.display.language, Language::Chinese);
        assert_eq!(options.display.theme, Theme::Dark);
        assert_eq!(options.display.motion, Motion::Off);
        for (tag, expected) in [
            ("en", Language::English),
            ("zh", Language::Chinese),
            ("zh-cn", Language::Chinese),
        ] {
            let args = ["--lang", tag].map(OsString::from);
            assert_eq!(parse_tui(".".into(), &args)?.0.display.language, expected);
        }
        for pair in flags.as_chunks::<2>().0 {
            let pair = pair.as_slice();
            assert!(parse_tui(".".into(), &[pair, pair].concat()).is_err());
            assert!(parse_tui(".".into(), &[pair[0].clone(), "bogus".into()]).is_err());
            let mut request = pair.to_vec();
            request.push("goal".into());
            assert!(parse(None, &request).is_err());
        }
        Ok(())
    }
    use super::*;

    #[test]
    fn only_explicit_review_commands_start_an_isolated_review() -> Result<(), Box<dyn Error>> {
        for command in [
            "/review",
            "/review branch topic main",
            "/review commit 1a2b3c4",
        ] {
            let args = ["--mode", "read-only", "--max-usd", "0.12", command].map(OsString::from);
            let (goal, options, _) = parse(None, &args)?;
            let Action::Review {
                target,
                limits,
                record,
            } = action(goal, options)?
            else {
                return Err("expected a review".into());
            };
            assert_eq!(target, ievolve_runtime::ReviewTarget::parse(command)?);
            assert_eq!(limits.usd_micros, 120_000);
            assert!(record.is_none());
        }
        for text in ["/reviewer", "Explain /review", "/review.md"] {
            let args = [OsString::from(text)];
            let (goal, options, _) = parse(None, &args)?;
            assert!(matches!(action(goal, options)?, Action::Run { goal, .. } if goal == text));
        }
        Ok(())
    }

    #[test]
    fn invalid_reviews_never_fall_back_to_an_agent_run() -> Result<(), Box<dyn Error>> {
        for (id, flags) in [
            (Some("session"), &["/review"][..]),
            (None, &["/review branch topic"]),
            (None, &["/review\ncommit HEAD"]),
            (None, &["--mode", "auto", "/review"]),
            (None, &["--mode", "ask", "/review"]),
            (None, &["--sandbox", "/review"]),
            (None, &["--plan", "--mode", "read-only", "/review"]),
            (None, &["--check", "Tests=true", "/review"]),
            (None, &["--remove-check", "Tests", "/review"]),
        ] {
            let args = flags.iter().map(OsString::from).collect::<Vec<_>>();
            let (goal, options, _) = parse(id, &args)?;
            assert!(action(goal, options).is_err(), "{flags:?}");
        }
        Ok(())
    }

    #[cfg(feature = "live")]
    #[test]
    fn review_forwards_the_recording_path() -> Result<(), Box<dyn Error>> {
        let args = ["--record", "review.json", "/review"].map(OsString::from);
        let (goal, options, _) = parse(None, &args)?;
        assert!(matches!(
            action(goal, options)?,
            Action::Review {record: Some(path), ..} if path == Path::new("review.json")
        ));
        Ok(())
    }

    #[test]
    fn model_options_apply_equally_to_new_resumed_and_interactive_runs()
    -> Result<(), Box<dyn Error>> {
        for (flags, expected) in [
            (&[][..], None),
            (&["--model", "qwen3:1.7b"], Some(("qwen3:1.7b", "none"))),
            (
                &["--effort", "max", "--model", "gpt-6.2-sol"],
                Some(("gpt-6.2-sol", "max")),
            ),
            (&["--effort", "low"], Some(("gpt-6-luna", "low"))),
        ] {
            let args = flags.iter().map(OsString::from).collect::<Vec<_>>();
            let run = flags
                .iter()
                .copied()
                .chain(["goal"])
                .map(OsString::from)
                .collect::<Vec<_>>();
            for selection in [
                parse(None, &run)?.2.model,
                parse(Some("session"), &run)?.2.model,
                parse_tui("project".into(), &args)?.1,
            ] {
                let value = selection.resolve(|| ievolve_runtime::select("gpt-6-luna", None))?;
                assert_eq!(
                    value
                        .as_ref()
                        .map(|s| (s.model.as_str(), s.effort.as_str())),
                    expected
                );
            }
        }
        Ok(())
    }

    #[test]
    fn shared_defaults_leave_resumed_models_and_explicit_flags_alone() -> Result<(), Box<dyn Error>>
    {
        let prefs = ievolve_runtime::desktop::UserPreferences {
            model: "gpt-6-luna".into(),
            effort: "none".into(),
            max_micros: Some(100),
            ..Default::default()
        };
        let flags = ModelFlags::default();
        assert_eq!(
            flags.with_defaults(&prefs, false).resolve(|| panic!())?,
            Some(prefs.selection()?)
        );
        assert_eq!(
            ModelFlags::default()
                .with_defaults(&prefs, true)
                .resolve(|| panic!())?,
            None
        );
        let explicit = ModelFlags {
            model: Some("gpt-6.2-sol"),
            effort: None,
        };
        assert_eq!(
            explicit.with_defaults(&prefs, false).resolve(|| panic!())?,
            Some(ievolve_runtime::select("gpt-6.2-sol", None)?)
        );
        let args = [
            "--motion",
            "full",
            "--mode",
            "read-only",
            "--max-usd",
            "0.000001",
        ]
        .map(OsString::from);
        let mut tui = parse_tui("project".into(), &args)?.0;
        let prefs = ievolve_runtime::desktop::UserPreferences {
            reduce_motion: true,
            mode: ievolve_runtime::desktop::GrantMode::Each,
            ..prefs
        };
        apply_display(&mut tui, &args, &prefs);
        assert_eq!(tui.display.motion, ievolve_tui::Motion::Full);
        assert_eq!(tui.mode, PermissionMode::ReadOnly);
        assert_eq!(tui.limits.usd_micros, 1);
        Ok(())
    }

    #[test]
    fn invalid_model_options_are_rejected_without_rerouting() -> Result<(), Box<dyn Error>> {
        for flags in [
            &["--model"][..],
            &["--effort"],
            &["--model", ""],
            &["--model", "qwen3:1.7b", "--model", "gpt-6-luna"],
            &["--effort", "low", "--effort", "high"],
            &["--model", "--effort"],
        ] {
            let args = flags.iter().map(OsString::from).collect::<Vec<_>>();
            let run = flags
                .iter()
                .copied()
                .chain(["goal"])
                .map(OsString::from)
                .collect::<Vec<_>>();
            assert!(parse_tui("project".into(), &args).is_err());
            assert!(parse(None, &run).is_err());
        }
        let args = ["--effort", "medium", "goal"].map(OsString::from);
        let flags = parse(Some("session"), &args)?.2.model;
        assert!(
            flags
                .resolve(|| ievolve_runtime::select("qwen3:1.7b", None))
                .is_err_and(|e| e.code == "unsupported_effort")
        );
        let args = ["--model", "unknown", "goal"].map(OsString::from);
        let flags = parse(None, &args)?.2.model;
        assert!(
            flags
                .resolve(|| Ok(Selection::default()))
                .is_err_and(|e| e.code == "unsupported_model")
        );
        Ok(())
    }

    #[test]
    fn events_require_a_session_and_an_unsigned_exclusive_cursor() -> Result<(), Box<dyn Error>> {
        let id = "0123456789abcdef0123456789abcdef";
        for (arg, expected) in [("0", 0), ("42", 42), ("18446744073709551615", u64::MAX)] {
            let args = ["--json", id, "--after", arg].map(OsString::from);
            let (session, after) = parse_events(&args)?;
            assert_eq!((session.0, after), (id, expected));
        }
        for bad in ["", "-1", "+1", "1.5", "4e2", " 2", "18446744073709551616"] {
            let args = ["--json", id, "--after", bad].map(OsString::from);
            assert!(parse_events(&args).is_err(), "{bad}");
        }
        for malformed in [
            &["--json", id][..],
            &["--json", id, "--after"],
            &["--json", id, "--after", "0", "1"],
            &["--json", id, "--after", "0", "--after", "1"],
            &[id, "--after", "0"],
            &["--json", "../session", "--after", "0"],
            &["--json", id, "--before", "1"],
            &["--json", "--after", "2", id],
        ] {
            let args = malformed.iter().map(OsString::from).collect::<Vec<_>>();
            assert!(parse_events(&args).is_err(), "{malformed:?}");
        }
        Ok(())
    }

    #[test]
    fn pack_event_has_the_same_public_fields_live_and_in_history() -> Result<(), Box<dyn Error>> {
        use serde_json::{Value, json};
        let event = json!({"Pack": {
            "id": "compat",
            "version": 2,
            "content_sha": "a".repeat(64),
            "moment": "before_finish",
            "reason": "path",
            "action": "require_evidence",
            "result": "pending",
            "effect_claim": "unproven"
        }});
        let update = Update {
            sequence: 8,
            event: serde_json::from_value(event.clone())?,
        };
        for (format, expected) in [
            (Output::Event, event.clone()),
            (Output::Numbered, json!({"sequence": 8, "event": event})),
        ] {
            let mut line = Vec::new();
            write_update(&mut line, &update, format)?;
            assert_eq!(serde_json::from_slice::<Value>(&line)?, expected);
            assert_eq!(line.last(), Some(&b'\n'));
        }
        Ok(())
    }

    #[test]
    fn pack_suspension_has_the_same_reason_and_recovery_live_and_in_history()
    -> Result<(), Box<dyn Error>> {
        use serde_json::{Value, json};
        let event = json!({"PackNotice": {
            "pack": "compat",
            "version": 1,
            "effect_claim": "unproven",
            "reason": "evidence_removed",
            "recovery": "Evaluate a new version with fresh evidence."
        }});
        let update = Update {
            sequence: 3,
            event: serde_json::from_value(event.clone())?,
        };
        for (format, expected) in [
            (Output::Event, event.clone()),
            (Output::Numbered, json!({"sequence": 3, "event": event})),
        ] {
            let mut line = Vec::new();
            write_update(&mut line, &update, format)?;
            assert_eq!(serde_json::from_slice::<Value>(&line)?, expected);
            assert_eq!(line.iter().filter(|&&c| c == b'\n').count(), 1);
        }
        Ok(())
    }

    #[test]
    fn only_event_snapshots_wrap_each_json_line_with_its_sequence() -> Result<(), RunError> {
        use ievolve_core::AgentEvent;
        let mut plain = Vec::new();
        let mut numbered = Vec::new();
        for update in [
            Update {
                sequence: 3,
                event: AgentEvent::Text("a\nb".into()),
            },
            Update {
                sequence: 4,
                event: AgentEvent::Discarded,
            },
        ] {
            write_update(&mut plain, &update, Output::Event)?;
            write_update(&mut numbered, &update, Output::Numbered)?;
        }
        assert_eq!(plain, b"{\"Text\":\"a\\nb\"}\n\"Discarded\"\n");
        assert_eq!(numbered, b"{\"sequence\":3,\"event\":{\"Text\":\"a\\nb\"}}\n{\"sequence\":4,\"event\":\"Discarded\"}\n");
        Ok(())
    }

    #[test]
    fn without_packs_only_applies_to_one_native_task() -> Result<(), Box<dyn Error>> {
        for id in [None, Some("session")] {
            let args = ["--without-packs", "--mode", "ask", "goal"].map(OsString::from);
            let (goal, options, flags) = parse(id, &args)?;
            assert!(flags.without_packs);
            assert_eq!(goal, "goal");
            assert_eq!(options.id, id);
            assert_eq!(options.mode, PermissionMode::Ask);
            assert!(!parse(id, &["goal".into()])?.2.without_packs);
            let duplicate = ["--without-packs", "--without-packs", "goal"].map(OsString::from);
            assert!(parse(id, &duplicate).is_err());
        }
        let review = ["--without-packs", "/review"].map(OsString::from);
        assert!(parse(None, &review).is_err());
        assert!(parse_tui(".".into(), &["--without-packs".into()]).is_err());
        Ok(())
    }

    #[test]
    fn limits_and_check_changes_apply_to_run_and_resume() -> Result<(), Box<dyn Error>> {
        for id in [None, Some("session")] {
            let goal = [OsString::from("goal")];
            let defaults = parse(id, &goal)?.1;
            assert_eq!(
                (defaults.limits.seconds, defaults.limits.tokens),
                (1200, 500_000)
            );
            assert!(defaults.checks.is_empty() && defaults.remove_checks.is_empty());
            let args = [
                "--mode",
                "ask",
                "--check",
                "Parser=LANG=C ./test --case=first",
                "--max-seconds",
                "90",
                "--max-tokens",
                "5000000000",
                "--max-usd",
                "1.25",
                "--max-turns",
                "3",
                "--remove-check",
                "Old",
                "--check",
                "Build=./build",
                "--remove-check",
                "Old lint",
                "goal",
            ]
            .map(OsString::from);
            let (goal, options, _) = parse(id, &args)?;
            assert_eq!(goal, "goal");
            assert_eq!(options.mode, PermissionMode::Ask);
            let limits = options.limits;
            assert_eq!(
                (
                    limits.turns,
                    limits.tokens,
                    limits.seconds,
                    limits.usd_micros
                ),
                (3, 5_000_000_000, 90, 1_250_000)
            );
            assert_eq!(options.checks.len(), 2);
            assert_eq!(options.checks[0].requirement, "Parser");
            assert_eq!(options.checks[0].command, "LANG=C ./test --case=first");
            assert_eq!(options.checks[1].command, "./build");
            assert_eq!(options.remove_checks, ["Old", "Old lint"]);
        }
        Ok(())
    }

    #[test]
    fn invalid_check_names_and_commands_are_rejected_without_echoing_them() {
        for (flag, value) in [
            ("--check", "bad\nname=true".to_owned()),
            ("--check", "bad=true\r".to_owned()),
            ("--check", " \t=test".to_owned()),
            ("--check", format!("{}=true", "a".repeat(513))),
            ("--check", format!("tests={}", "a".repeat(4097))),
            ("--remove-check", " \n".to_owned()),
            ("--remove-check", "文".repeat(171)),
        ] {
            let args = [flag, &value, "goal"].map(OsString::from);
            assert!(parse(None, &args).is_err_and(|err| err.to_string() == super::super::USAGE));
        }
        let mut flags = Vec::new();
        for i in 0..65 {
            flags.push(OsString::from("--check"));
            flags.push(OsString::from(format!("check{i}=true")));
        }
        flags.push(OsString::from("goal"));
        assert!(parse(None, &flags).is_err());
    }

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
            let (goal, opts, _) = parse(id, &args)?;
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
