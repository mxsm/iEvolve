use crate::{
    args::{Events, Launch, Mode, Model, Open, Review, SessionId, Target, Task, Undo, usage},
    confirm, doctor,
    input::{self, Prompt},
    interactive,
    output::{Printer, write_line},
    project::Project,
    sessions,
};
use ievolve_runtime::{
    Action, CloudAccess, Control, LaunchOptions, PermissionMode, Picture, ReviewTarget, Selection,
    SessionOptions, desktop::UserPreferences,
};
use std::{
    error::Error,
    io::{self, Write},
    path::{Path, PathBuf},
};

// Replay the exact outgoing JSON, including whitespace and number spellings.
fn write_requests(mut out: impl Write, requests: &[Vec<u8>]) -> io::Result<()> {
    for request in requests {
        out.write_all(request)?;
        out.write_all(b"\n")?;
    }
    out.flush()
}

pub(super) fn watch(project: &Path, session: &SessionId) -> Result<(), Box<dyn Error>> {
    let id = sessions::matching(project, session)?;
    let requests = CloudAccess::system()?.watch(project, &id)?;
    Ok(write_requests(io::stdout().lock(), &requests)?)
}

/// The user stopped the task. Completed work stays in the session.
#[derive(Debug)]
pub(super) struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stopped. Completed work was kept.")
    }
}

impl Error for Interrupted {}

pub(super) fn events(project: &Path, events: &Events) -> Result<(), Box<dyn Error>> {
    let id = sessions::matching(project, &events.session)?;
    let updates = CloudAccess::system()?.events(project, &id, events.after)?;
    if events.progress {
        return Ok(write_progress(io::stdout().lock(), &updates)?);
    }
    Ok(write_events(io::stdout().lock(), &updates, events.timings)?)
}

fn write_progress(
    mut out: impl Write,
    updates: &[ievolve_runtime::Update],
) -> Result<(), ievolve_core::RunError> {
    use ievolve_runtime::agents::progress::ProgressLine;
    for update in updates {
        if let Some(step) = ProgressLine::from_event(&update.event) {
            write_line(
                &mut out,
                &serde_json::json!({"sequence":update.sequence,"step":step}),
            )?;
        }
    }
    Ok(())
}

fn write_events(
    mut out: impl Write,
    updates: &[ievolve_runtime::Update],
    timings: bool,
) -> Result<(), ievolve_core::RunError> {
    for update in updates {
        if !timings || matches!(update.event, ievolve_core::AgentEvent::Timing(_)) {
            write_line(&mut out, update)?;
        }
    }
    Ok(())
}

pub(super) async fn undo(project: &Path, undo: &Undo) -> Result<(), Box<dyn Error>> {
    let id = sessions::matching(project, &undo.session)?;
    let (id, message) = (id.as_str(), undo.message);
    let result = CloudAccess::system()?
        .act(project, Action::Undo { id, message }, |_| Ok(()))
        .await;
    if let Err(error) = result {
        return match error.code.as_str() {
            "session_busy" => Err(sessions::failed("session_busy", id)),
            _ => Err(error.into()),
        };
    }
    println!("Restored the project and conversation to before message {message}.");
    Ok(())
}

/// Resolve the model named on the command line. An effort alone applies to the
/// current model.
pub(super) fn explicit_model(
    flags: &Model,
    current: &str,
) -> Result<Option<Selection>, clap::Error> {
    let (model, effort) = (flags.model.as_deref(), flags.effort.as_deref());
    if model.is_none() && effort.is_none() {
        return Ok(None);
    }
    ievolve_runtime::select(model.unwrap_or(current), effort)
        .map(Some)
        .map_err(|error| {
            let named = match error.code.as_str() {
                "unsupported_effort" => effort.map(|level| format!("--effort {level:?}: ")),
                _ => model.map(|name| format!("--model {name:?}: ")),
            };
            usage(format!(
                "{}{} ({})",
                named.unwrap_or_default(),
                ievolve_runtime::model_hint(&error.code).unwrap_or_default(),
                error.code
            ))
        })
}

/// A new session starts with the saved preference. A resumed one keeps its
/// model unless the command line names another.
fn selection(
    flags: &Model,
    client: &CloudAccess,
    prefs: &UserPreferences,
    project: &Path,
    session: Option<&str>,
) -> Result<Option<Selection>, Box<dyn Error>> {
    let current = match session {
        Some(id) if flags.model.is_none() && flags.effort.is_some() => {
            client.session_model(project, id)?.model
        }
        _ => prefs.model.clone(),
    };
    match explicit_model(flags, &current)? {
        None if session.is_none() => Ok(Some(prefs.selection().inspect_err(|e| explain(&e.code))?)),
        selection => Ok(selection),
    }
}

fn explain(code: &str) {
    if let Some(hint) = ievolve_runtime::model_hint(code) {
        eprintln!("{hint}");
    }
}

pub(super) fn open(project: &Project, id: Option<&str>, open: &Open) -> Result<(), Box<dyn Error>> {
    if let Some(output) = open.launch.record.path() {
        validate_record(output, &project.root)?;
    }
    let client = project.client()?;
    let prefs = client.preferences()?;
    let mut options = interface(
        project.root.clone(),
        id,
        open,
        &prefs,
        client.interface_mode()?,
        display(open, &client)?,
    )?;
    options.pictures = pictures(&open.launch)?;
    options.selection = selection(&open.launch.model, &client, &prefs, &project.root, id)?;
    ievolve_tui::open(client, options)
}

/// The options of the command line win over what was saved before.
pub(super) fn display(
    open: &Open,
    client: &CloudAccess,
) -> Result<ievolve_tui::DisplayOptions, Box<dyn Error>> {
    Ok(looks(open, &client.preferences()?, client.keeps_history()))
}

fn looks(
    open: &Open,
    prefs: &UserPreferences,
    keeps_history: Option<bool>,
) -> ievolve_tui::DisplayOptions {
    use ievolve_tui::{Motion, Theme};
    let theme = if prefs.theme == "dark" {
        Theme::Dark
    } else {
        Theme::default()
    };
    let motion = if prefs.reduce_motion {
        Motion::Off
    } else {
        Motion::default()
    };
    ievolve_tui::DisplayOptions {
        language: open.lang.unwrap_or_default(),
        theme: open.theme.unwrap_or(theme),
        motion: open.motion.unwrap_or(motion),
        screen: open.screen(keeps_history),
    }
}

/// Command-line options win over saved preferences. A resumed session starts
/// read-only, so a preference cannot raise its permissions.
fn interface(
    project: PathBuf,
    id: Option<&str>,
    open: &Open,
    prefs: &UserPreferences,
    mode: PermissionMode,
    display: ievolve_tui::DisplayOptions,
) -> Result<ievolve_tui::Options, clap::Error> {
    let mode = if id.is_none() {
        mode
    } else {
        PermissionMode::ReadOnly
    };
    let mut launch = choices(&open.launch, mode, false)?;
    launch.limits.usd_micros = prefs.cap(launch.limits.usd_micros);
    Ok(ievolve_tui::Options {
        display,
        project,
        id: id.map(Into::into),
        prompt: open.prompt.clone(),
        selection: None,
        launch,
        pictures: vec![],
        record: open.launch.record.path().map(Into::into),
    })
}

/// Combine the options of a task with the mode that applies without them.
fn choices(
    flags: &Launch,
    default: PermissionMode,
    approve_plan: bool,
) -> Result<LaunchOptions, clap::Error> {
    let planning = flags.plan || flags.permission_mode == Some(Mode::Plan);
    let chosen = match flags.permission_mode {
        Some(Mode::ReadOnly) => Some(PermissionMode::ReadOnly),
        Some(Mode::Ask) => Some(PermissionMode::Ask),
        Some(Mode::Auto) => Some(PermissionMode::Auto),
        Some(Mode::Plan) | None => None,
    };
    let mode = chosen.unwrap_or(match default {
        PermissionMode::ReadOnly if planning || approve_plan => PermissionMode::Ask,
        mode => mode,
    });
    if approve_plan && (planning || mode == PermissionMode::ReadOnly) {
        return Err(usage(
            "--approve-plan needs --permission-mode ask or auto to carry out the plan",
        ));
    }
    // Planning runs its commands in a read-only sandbox, so it can go ahead.
    let plan = planning.then(|| chosen.unwrap_or(PermissionMode::Auto));
    if !flags.deny_write.is_empty() && plan.unwrap_or(mode) == PermissionMode::ReadOnly {
        return Err(usage(
            "--deny-write needs --permission-mode ask or auto. This task cannot change files",
        ));
    }
    Ok(LaunchOptions {
        mode,
        plan,
        discard_changes: false,
        denied: flags.deny_write.clone(),
        checks: flags.check.clone(),
        remove_checks: flags.remove_check.clone(),
        without_packs: flags.without_packs,
        limits: flags.limits.resolve(),
    })
}

/// Read the files that the user attached on the command line.
fn pictures(flags: &Launch) -> Result<Vec<Picture>, Box<dyn Error>> {
    flags
        .image
        .iter()
        .map(|path| {
            Picture::file(path).map_err(|error| {
                usage(format!(
                    "Cannot attach {path:?}. Use a PNG or JPEG up to 4 MiB, 4096 pixels per side and 8 megapixels ({})",
                    error.code
                ))
                .into()
            })
        })
        .collect()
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

/// Build the options of a task that runs without the interface.
fn task_options(
    task: &Task,
    approve_plan: bool,
    prompt: &Prompt,
) -> Result<LaunchOptions, clap::Error> {
    // A review runs in isolation. Never hand the text to an agent instead.
    if prompt.text.split_whitespace().next() == Some("/review") {
        return Err(usage(
            "exec cannot start a review. Use ievolve review with --branch and --base or --commit",
        ));
    }
    if task.sandbox && !task.launch.deny_write.is_empty() {
        return Err(usage(
            "--deny-write needs --permission-mode ask or auto. This task cannot change files",
        ));
    }
    let default = if task.sandbox {
        PermissionMode::Auto
    } else {
        PermissionMode::ReadOnly
    };
    let mut launch = choices(&task.launch, default, approve_plan)?;
    launch.discard_changes = task.sandbox;
    Ok(launch)
}

fn review_target(review: &Review) -> Result<ReviewTarget, clap::Error> {
    let (command, target) = match (&review.branch, &review.base, &review.commit) {
        (Some(branch), Some(base), _) => (
            format!("/review branch {branch} {base}"),
            ReviewTarget::Branch {
                branch: branch.clone(),
                base: base.clone(),
            },
        ),
        (_, _, Some(id)) => (
            format!("/review commit {id}"),
            ReviewTarget::Commit(id.clone()),
        ),
        _ => return Ok(ReviewTarget::Working),
    };
    // The runtime decides which names are valid.
    match ReviewTarget::parse(&command) {
        Ok(parsed) if parsed == target => Ok(target),
        _ => Err(usage(
            "Give --branch and --base local branch names, or --commit a commit ID",
        )),
    }
}

pub(super) async fn run(
    project: &Project,
    session: Option<&Target>,
    task: &Task,
    approve_plan: bool,
) -> Result<(), Box<dyn Error>> {
    let prompt = input::prompt(task.prompt.as_deref(), task.no_stdin)?;
    let mut launch = task_options(task, approve_plan, &prompt)?;
    let pictures = pictures(&task.launch)?;
    let id = session
        .map(|target| sessions::find(&project.root, target))
        .transpose()?;
    let id = id.as_deref();
    let printer = Printer::new(&task.output, confirm::attended() && !prompt.piped)?;
    let client = project.client()?;
    let prefs = client.preferences()?;
    launch.limits.usd_micros = prefs.cap(launch.limits.usd_micros);
    if launch.session_mode() == ievolve_runtime::SessionMode::Auto
        && let Some(fault) = ievolve_runtime::sandbox_fault()
    {
        let (problem, fix) = doctor::explain(fault);
        eprintln!(
            "Auto mode is unavailable. {problem}. {fix} This task can only read files. To review individual text edits, use --permission-mode ask in an interactive terminal."
        );
    }
    let user = interactive::user(prompt.piped, pictures);
    let options = SessionOptions {
        id,
        record: task.launch.record.path(),
        user: user.as_deref(),
        ..launch.turn(approve_plan)
    };
    let control = launch.control(Control::default().from_command());
    let action = Action::Run {
        goal: &prompt.text,
        options,
    };
    let selection = selection(&task.launch.model, &client, &prefs, &project.root, id)?;
    execute(project, client, selection, action, control, printer).await
}

pub(super) async fn review(project: &Project, review: &Review) -> Result<(), Box<dyn Error>> {
    let target = review_target(review)?;
    let printer = Printer::new(&review.output, confirm::attended())?;
    let client = project.client()?;
    let prefs = client.preferences()?;
    let mut limits = review.limits.resolve();
    limits.usd_micros = prefs.cap(limits.usd_micros);
    let action = Action::Review {
        target,
        limits,
        record: review.record.path(),
    };
    let selection = selection(&review.model, &client, &prefs, &project.root, None)?;
    execute(
        project,
        client,
        selection,
        action,
        Control::default(),
        printer,
    )
    .await
}

async fn execute(
    project: &Project,
    mut client: CloudAccess,
    selection: Option<Selection>,
    action: Action<'_>,
    control: Control,
    mut printer: Printer,
) -> Result<(), Box<dyn Error>> {
    if let Some(selection) = selection {
        client = client.with_model(selection);
    }
    let record = match &action {
        Action::Run { options, .. } => options.record,
        Action::Review { record, .. } => *record,
        _ => None,
    };
    if let Some(output) = record {
        validate_record(output, &project.root)?;
    }
    interactive::stop_on_interrupt(control.clone());
    let session = match &action {
        Action::Run { options, .. } => options.id.map(str::to_owned),
        _ => None,
    };
    let mut opened = false;
    let result = client
        .act_controlled(&project.root, action, control.clone(), |update| {
            // Only a foreground terminal request with a committed update
            // belongs in recent projects. Catalog failures cannot fail a run.
            if !opened {
                opened = true;
                let _ = client.remember_project(&project.root);
            }
            printer.update(&update)
        })
        .await;
    let interrupted = result.is_err() && control.cancelled();
    printer.finish(&result, interrupted)?;
    if interrupted {
        return Err(Interrupted.into());
    }
    if let Err(error) = &result {
        if error.code == "project_consent_required" {
            eprintln!(
                "Review project access with ievolve egress allow openai or ievolve egress allow deepseek for the selected provider."
            );
        } else if let Some(id) = &session
            && error.code == "session_busy"
        {
            return Err(sessions::failed(&error.code, id));
        } else {
            explain(&error.code);
        }
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Cli, Command, Exec, parse};
    use ievolve_core::RunError;
    use ievolve_runtime::Update;

    type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

    const SESSION: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn progress_replays_the_desktop_stream_without_private_payloads_or_extra_charges() -> Result {
        use ievolve_runtime::agents::progress::ProgressStream;
        let fixture: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/external-progress.json"
        ))?;
        let mut stream = ProgressStream::default();
        let updates = fixture
            .iter()
            .filter_map(|raw| stream.observe(raw))
            .enumerate()
            .map(|(i, event)| Update {
                sequence: 10 + i as u64,
                event,
            })
            .collect::<Vec<_>>();
        let mut output = vec![];
        write_progress(&mut output, &updates)?;
        let text = String::from_utf8(output)?;
        assert!(
            !text.contains("sentinel") && !text.contains("<button>") && !text.contains("Finished")
        );
        let rows = text
            .lines()
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<serde_json::Result<Vec<_>>>()?;
        assert_eq!(
            rows.iter()
                .map(|r| r["step"]["action"].as_str().unwrap_or_default())
                .collect::<Vec<_>>(),
            [
                "read",
                "usage",
                "hookWarning",
                "completed",
                "tool",
                "failed",
                "usage"
            ]
        );
        assert_eq!(rows[6]["step"]["value"], "9007199254740993");
        let cursor = rows[3]["sequence"].as_u64().ok_or("cursor")?;
        let tail = updates
            .iter()
            .filter(|e| e.sequence > cursor)
            .cloned()
            .collect::<Vec<_>>();
        let mut again = vec![];
        write_progress(&mut again, &tail)?;
        assert_eq!(
            String::from_utf8(again)?.lines().collect::<Vec<_>>(),
            text.lines().skip(4).collect::<Vec<_>>()
        );
        Ok(())
    }

    #[test]
    fn timings_exclude_conversation_and_keep_the_original_sequence() -> Result {
        use ievolve_core::{AgentEvent, Timing, TimingOutcome, Work};
        let updates = [
            AgentEvent::Text("private reply".into()),
            AgentEvent::Thinking("private reasoning".into()),
            AgentEvent::ToolStarted {
                id: "private-id".into(),
                name: "private-tool".into(),
                effects: vec![ievolve_core::Effect::Read("private-file".into())],
            },
            AgentEvent::Timing(Timing {
                version: 1,
                run: 2,
                turn: 1,
                start_ms: 40,
                elapsed_ms: 45,
                outcome: TimingOutcome::Completed,
                work: Work::Run,
            }),
            AgentEvent::Notice("private command".into()),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, event)| Update {
            sequence: i as u64 + 1,
            event,
        })
        .collect::<Vec<_>>();
        let mut buf = vec![];
        write_events(&mut buf, &updates, true)?;
        assert_eq!(serde_json::from_slice::<Update>(&buf)?, updates[3]);
        assert!(!String::from_utf8(buf)?.contains("private"));
        let mut all = vec![];
        write_events(&mut all, &updates, false)?;
        assert_eq!(String::from_utf8(all)?.lines().count(), 5);
        Ok(())
    }

    fn write_update(
        out: impl Write,
        update: &Update,
        numbered: bool,
    ) -> std::result::Result<(), RunError> {
        if numbered {
            write_line(out, update)
        } else {
            write_line(out, &update.event)
        }
    }

    fn typed() -> Prompt {
        Prompt {
            text: "goal".into(),
            piped: false,
        }
    }

    fn cli(args: &[&str]) -> std::result::Result<Cli, clap::Error> {
        parse(args.iter().map(Into::into))
    }

    /// Parse a new task or a follow-up and pass its options to `check`.
    fn requested<T>(
        resume: bool,
        flags: &[&str],
        check: impl FnOnce(&Task, SessionOptions<'_>) -> T,
    ) -> Result<T> {
        let prefix = if resume {
            &["exec", "resume", "--json", SESSION][..]
        } else {
            &["exec", "--json"]
        };
        let command = cli(&[prefix, flags, &["goal"]].concat())?.command;
        let Some(Command::Exec(exec)) = command else {
            return Err("expected a task".into());
        };
        Ok(match *exec {
            Exec::New(task) => check(&task, task_options(&task, false, &typed())?.turn(false)),
            Exec::Resume(follow) => {
                assert!(matches!(follow.target(), Some(Target::Session(_))));
                let launch = task_options(&follow.task, follow.approve_plan, &typed())?;
                check(&follow.task, launch.turn(follow.approve_plan))
            }
        })
    }

    fn opened(flags: &[&str], prefs: &UserPreferences) -> Result<ievolve_tui::Options> {
        let open = cli(flags)?.open;
        Ok(interface(
            "project".into(),
            None,
            &open,
            prefs,
            PermissionMode::Ask,
            looks(&open, prefs, None),
        )?)
    }

    #[test]
    fn display_flags_are_local_to_the_terminal() -> Result {
        use ievolve_tui::{Language, Motion, Screen, Theme};
        let prefs = UserPreferences::default();
        let defaults = opened(&[], &prefs)?;
        assert_eq!(defaults.display, Default::default());
        assert_eq!(defaults.launch.mode, PermissionMode::Ask);
        assert!(defaults.prompt.is_none());
        let flags = [
            ["--lang", "zh-CN"],
            ["--theme", "dark"],
            ["--motion", "off"],
        ];
        let options = opened(&flags.concat(), &prefs)?;
        assert_eq!(options.display.language, Language::Chinese);
        assert_eq!(options.display.theme, Theme::Dark);
        assert_eq!(options.display.motion, Motion::Off);
        for (tag, expected) in [
            ("en", Language::English),
            ("zh", Language::Chinese),
            ("zh-cn", Language::Chinese),
        ] {
            assert_eq!(opened(&["--lang", tag], &prefs)?.display.language, expected);
        }
        for pair in flags {
            assert!(cli(&[pair, pair].concat()).is_err());
            assert!(cli(&[pair[0], "bogus"]).is_err());
            assert!(requested(false, &pair, |_, _| ()).is_err());
        }
        for (flag, screen) in [
            ("--no-alt-screen", Screen::Scrollback),
            ("--fullscreen", Screen::Full),
        ] {
            assert_eq!(opened(&[flag], &prefs)?.display.screen, screen);
            assert!(requested(false, &[flag], |_, _| ()).is_err());
        }
        assert!(cli(&["--fullscreen", "--no-alt-screen"]).is_err());
        Ok(())
    }

    #[test]
    fn a_prompt_opens_the_interface_with_the_same_options() -> Result {
        let prefs = UserPreferences::default();
        let options = opened(&["--mode", "ask", "Fix the empty cart"], &prefs)?;
        assert_eq!(options.prompt.as_deref(), Some("Fix the empty cart"));
        assert_eq!(options.launch.mode, PermissionMode::Ask);
        let args = cli(&["resume", SESSION, "Continue", "--max-usd", "0.5"])?;
        let Some(Command::Resume(resume)) = args.command else {
            return Err("expected a session".into());
        };
        let Some(Target::Session(id)) = resume.target() else {
            return Err("expected a session".into());
        };
        let id = Some(id.as_str());
        let mode = PermissionMode::Ask;
        let options = interface(
            "project".into(),
            id,
            &resume.open,
            &prefs,
            mode,
            looks(&resume.open, &prefs, None),
        )?;
        assert_eq!(options.id.as_deref(), Some(SESSION));
        assert_eq!(options.prompt.as_deref(), Some("Continue"));
        assert_eq!(options.launch.limits.usd_micros, 500_000);
        Ok(())
    }

    #[test]
    fn a_task_option_means_the_same_in_the_interface() -> Result {
        let prefs = UserPreferences::default();
        for flags in [
            &["--mode", "ask"][..],
            &["--mode", "ask", "--sandbox-mode", "required"],
            &["--mode", "auto", "--deny-write", "deploy"],
            &["--mode", "read-only"],
            &["--permission-mode", "plan"],
            &["--plan"],
            &["--plan", "--mode", "ask"],
            &[
                "--mode",
                "ask",
                "--check",
                "Tests=true",
                "--remove-check",
                "Lint",
            ],
            &["--mode", "ask", "--without-packs"],
            &["--mode", "ask", "--max-turns", "3", "--max-seconds", "9"],
            &["--mode", "ask", "--max-tokens", "9", "--max-usd", "0.1"],
        ] {
            let command = cli(&[&["exec"], flags, &["goal"]].concat())?.command;
            let Some(Command::Exec(exec)) = command else {
                return Err("expected a task".into());
            };
            let Exec::New(task) = *exec else {
                return Err("expected a new task".into());
            };
            let given = task_options(&task, false, &typed())?;
            assert_eq!(opened(flags, &prefs)?.launch, given, "{flags:?}");
        }
        let denied = ["--mode", "read-only", "--deny-write", "deploy"];
        assert!(opened(&denied, &prefs).is_err());
        assert!(requested(false, &denied, |_, _| ()).is_err());
        Ok(())
    }

    #[test]
    fn the_legacy_sandbox_switch_still_disables_publication() -> Result {
        for resume in [false, true] {
            requested(
                resume,
                &["--sandbox", "--sandbox-mode", "required"],
                |_, options| {
                    assert!(matches!(options.writes, ievolve_runtime::Writes::Disabled));
                    assert_eq!(options.mode, PermissionMode::Auto);
                },
            )?;
        }
        Ok(())
    }

    #[test]
    fn attached_images_are_read_before_anything_starts() -> Result {
        let dir = tempfile::tempdir()?;
        let bad = dir.path().join("bad.png");
        std::fs::write(&bad, "not an image")?;
        let bad = bad.to_str().ok_or("path")?;
        for prefix in [&[][..], &["exec"]] {
            let args = [prefix, &["-i", bad, "goal"]].concat();
            let cli = cli(&args)?;
            let launch = match &cli.command {
                None => &cli.open.launch,
                Some(Command::Exec(exec)) => match &**exec {
                    Exec::New(task) => &task.launch,
                    Exec::Resume(_) => return Err("expected a new task".into()),
                },
                _ => return Err("expected a task".into()),
            };
            let Err(error) = pictures(launch) else {
                return Err("expected an error".into());
            };
            assert!(error.is::<clap::Error>());
            assert!(error.to_string().contains("bad.png"));
        }
        assert!(cli(&["-i", "a.png", "-i", "b.png", "-i", "c.png"]).is_err());
        Ok(())
    }

    #[test]
    fn reviews_name_one_target_and_validate_it() -> Result {
        let target = |flags: &[&str]| -> Result<ReviewTarget> {
            match cli(&[&["review", "--json"], flags].concat())?.command {
                Some(Command::Review(review)) => Ok(review_target(&review)?),
                _ => Err("expected a review".into()),
            }
        };
        for (flags, command) in [
            (&[][..], "/review"),
            (
                &["--branch", "topic", "--base", "main"],
                "/review branch topic main",
            ),
            (&["--commit", "1a2b3c4"], "/review commit 1a2b3c4"),
        ] {
            assert_eq!(target(flags)?, ReviewTarget::parse(command)?);
        }
        for flags in [
            &["--branch", "topic"][..],
            &["--base", "main"],
            &["--branch", "topic", "--base", ""],
            &["--branch", "a b", "--base", ""],
            &["--branch", "topic", "--base", "main\n"],
            &["--commit", ""],
            &["--commit", "1a2b3c4 extra"],
            &["--commit", "1a2b3c4", "--branch", "a", "--base", "b"],
            &["--permission-mode", "auto"],
            &["--plan"],
            &["--check", "Tests=true"],
            &["--without-packs"],
        ] {
            assert!(target(flags).is_err(), "{flags:?}");
        }
        Ok(())
    }

    #[test]
    fn a_review_request_never_falls_back_to_an_agent_run() -> Result {
        let accepted = |text: &str| -> Result<bool> {
            let command = cli(&["exec", "--json", "--", text])?.command;
            let prompt = Prompt {
                text: text.into(),
                piped: false,
            };
            let Some(Command::Exec(exec)) = command else {
                return Err("expected a task".into());
            };
            match *exec {
                Exec::New(task) => Ok(task_options(&task, false, &prompt).is_ok()),
                Exec::Resume(_) => Err("expected a new task".into()),
            }
        };
        for text in ["/review", " /review branch topic", "/review\ncommit HEAD"] {
            assert!(!accepted(text)?, "{text:?}");
        }
        for text in ["/reviewer", "Explain /review", "/review.md"] {
            assert!(accepted(text)?, "{text:?}");
        }
        Ok(())
    }

    #[test]
    fn model_options_apply_equally_to_new_resumed_and_interactive_runs() -> Result {
        for (flags, expected) in [
            (&[][..], None),
            (&["--model", "qwen3:1.7b"], Some(("qwen3:1.7b", "none"))),
            (
                &["--effort", "max", "-m", "gpt-6.2-sol"],
                Some(("gpt-6.2-sol", "max")),
            ),
            (&["--effort", "low"], Some(("gpt-6-luna", "low"))),
        ] {
            let chosen = |model: &Model| explicit_model(model, "gpt-6-luna");
            for selection in [
                requested(false, flags, |task, _| chosen(&task.launch.model))??,
                requested(true, flags, |task, _| chosen(&task.launch.model))??,
                chosen(&cli(flags)?.open.launch.model)?,
            ] {
                assert_eq!(
                    selection
                        .as_ref()
                        .map(|s| (s.model.as_str(), s.effort.as_str())),
                    expected
                );
            }
        }
        Ok(())
    }

    #[test]
    fn shared_defaults_leave_resumed_models_and_explicit_flags_alone() -> Result {
        let prefs = UserPreferences {
            model: "gpt-6-luna".into(),
            effort: "none".into(),
            max_micros: Some(100),
            ..Default::default()
        };
        let client = CloudAccess::system()?;
        let chosen = |flags: &[&str], session| {
            selection(
                &cli(flags)?.open.launch.model,
                &client,
                &prefs,
                Path::new("missing"),
                session,
            )
        };
        assert_eq!(chosen(&[], None)?, Some(prefs.selection()?));
        assert_eq!(chosen(&[], Some(SESSION))?, None);
        for session in [None, Some(SESSION)] {
            assert_eq!(
                chosen(&["--model", "gpt-6.2-sol"], session)?,
                Some(ievolve_runtime::select("gpt-6.2-sol", None)?)
            );
        }
        assert_eq!(
            chosen(&["--effort", "low"], None)?,
            Some(ievolve_runtime::select("gpt-6-luna", Some("low"))?)
        );
        let prefs = UserPreferences {
            reduce_motion: true,
            mode: ievolve_runtime::desktop::GrantMode::Each,
            theme: "dark".into(),
            max_micros: Some(100),
            ..Default::default()
        };
        let saved = opened(&[], &prefs)?;
        assert_eq!(saved.display.motion, ievolve_tui::Motion::Off);
        assert_eq!(saved.display.theme, ievolve_tui::Theme::Dark);
        assert_eq!(saved.launch.mode, PermissionMode::Ask);
        assert_eq!(saved.launch.limits.usd_micros, 100);
        let explicit = opened(
            &[
                "--motion",
                "full",
                "--theme",
                "terminal",
                "--mode",
                "read-only",
                "--max-usd",
                "0.000001",
            ],
            &prefs,
        )?;
        assert_eq!(explicit.display, Default::default());
        assert_eq!(explicit.launch.mode, PermissionMode::ReadOnly);
        assert_eq!(explicit.launch.limits.usd_micros, 1);
        // A resumed session keeps its own mode, so a preference cannot raise it.
        let open = cli(&[])?.open;
        let resumed = interface(
            "project".into(),
            Some(SESSION),
            &open,
            &prefs,
            PermissionMode::Ask,
            looks(&open, &prefs, None),
        )?;
        assert_eq!(resumed.launch.mode, PermissionMode::ReadOnly);
        Ok(())
    }

    #[test]
    fn invalid_model_options_are_rejected_without_rerouting() -> Result {
        for flags in [
            &["--model"][..],
            &["--effort"],
            &["--model", ""],
            &["--model", "qwen3:1.7b", "--model", "gpt-6-luna"],
            &["--effort", "low", "--effort", "high"],
            &["--model", "--effort"],
        ] {
            assert!(cli(flags).is_err(), "{flags:?}");
            if flags.len() > 1 {
                assert!(requested(false, flags, |_, _| ()).is_err(), "{flags:?}");
            }
        }
        for (flags, current, named, code) in [
            (
                ["--effort", "medium"],
                "qwen3:1.7b",
                "--effort \"medium\"",
                "unsupported_effort",
            ),
            (
                ["--model", "unknown"],
                "gpt-6-luna",
                "--model \"unknown\"",
                "unsupported_model",
            ),
        ] {
            let Err(error) = explicit_model(&cli(&flags)?.open.launch.model, current) else {
                return Err("expected a usage error".into());
            };
            assert_eq!(error.exit_code(), 2);
            let text = error.to_string();
            assert!(text.contains(named) && text.contains(code), "{text}");
        }
        Ok(())
    }

    #[test]
    fn pack_event_has_the_same_public_fields_live_and_in_history() -> Result {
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
        for (numbered, expected) in [
            (false, event.clone()),
            (true, json!({"sequence": 8, "event": event})),
        ] {
            let mut line = Vec::new();
            write_update(&mut line, &update, numbered)?;
            assert_eq!(serde_json::from_slice::<Value>(&line)?, expected);
            assert_eq!(line.last(), Some(&b'\n'));
        }
        Ok(())
    }

    #[test]
    fn pack_suspension_has_the_same_reason_and_recovery_live_and_in_history() -> Result {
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
        for (numbered, expected) in [
            (false, event.clone()),
            (true, json!({"sequence": 3, "event": event})),
        ] {
            let mut line = Vec::new();
            write_update(&mut line, &update, numbered)?;
            assert_eq!(serde_json::from_slice::<Value>(&line)?, expected);
            assert_eq!(line.iter().filter(|&&c| c == b'\n').count(), 1);
        }
        Ok(())
    }

    #[test]
    fn only_event_snapshots_wrap_each_json_line_with_its_sequence() -> Result {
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
            write_update(&mut plain, &update, false)?;
            write_update(&mut numbered, &update, true)?;
        }
        assert_eq!(plain, b"{\"Text\":\"a\\nb\"}\n\"Discarded\"\n");
        assert_eq!(numbered, b"{\"sequence\":3,\"event\":{\"Text\":\"a\\nb\"}}\n{\"sequence\":4,\"event\":\"Discarded\"}\n");
        Ok(())
    }

    #[test]
    fn without_packs_only_applies_to_one_native_task() -> Result {
        for resume in [false, true] {
            let flags = ["--without-packs", "--mode", "ask"];
            requested(resume, &flags, |task, options| {
                assert!(task.launch.without_packs);
                assert_eq!(task.prompt.as_deref(), Some("goal"));
                assert_eq!(options.mode, PermissionMode::Ask);
            })?;
            assert!(!requested(resume, &[], |task, _| task
                .launch
                .without_packs)?);
            let duplicate = ["--without-packs", "--without-packs"];
            assert!(requested(resume, &duplicate, |_, _| ()).is_err());
        }
        assert!(cli(&["--without-packs"])?.open.launch.without_packs);
        Ok(())
    }

    #[test]
    fn limits_and_check_changes_apply_to_run_and_resume() -> Result {
        for resume in [false, true] {
            requested(resume, &[], |_, options| {
                assert_eq!(
                    (options.limits.seconds, options.limits.tokens),
                    (1200, 500_000)
                );
                assert!(options.checks.is_empty() && options.remove_checks.is_empty());
            })?;
            let flags = [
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
            ];
            requested(resume, &flags, |task, options| {
                assert_eq!(task.prompt.as_deref(), Some("goal"));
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
            })?;
        }
        Ok(())
    }

    #[test]
    fn invalid_check_names_and_commands_name_the_option() {
        for (flag, value) in [
            ("--check", "bad\nname=true".to_owned()),
            ("--check", "bad=true\r".to_owned()),
            ("--check", " \t=test".to_owned()),
            ("--check", format!("{}=true", "a".repeat(513))),
            ("--check", format!("tests={}", "a".repeat(4097))),
            ("--check", "--mode".to_owned()),
            ("--remove-check", " \n".to_owned()),
            ("--remove-check", "文".repeat(171)),
            ("--remove-check", "--plan".to_owned()),
        ] {
            let error = requested(false, &[flag, &value], |_, _| ());
            assert!(error.is_err_and(|e| e.to_string().contains(flag)), "{flag}");
        }
        let checks: Vec<_> = (0..65).map(|i| format!("check{i}=true")).collect();
        let flags: Vec<_> = checks
            .iter()
            .flat_map(|check| ["--check", check.as_str()])
            .collect();
        assert!(requested(false, &flags, |_, _| ()).is_err());
        assert!(requested(false, &flags[2..], |_, _| ()).is_ok());
    }

    #[test]
    fn permission_defaults_and_overrides() -> Result {
        use PermissionMode::*;
        for (resume, flags, mode, plan, approval) in [
            (false, &[][..], ReadOnly, false, false),
            (false, &["--mode", "read-only"], ReadOnly, false, false),
            (false, &["--sandbox"], Auto, false, false),
            (false, &["--plan"], Auto, true, false),
            (false, &["--permission-mode", "plan"], Auto, true, false),
            (false, &["--mode", "ask", "--plan"], Ask, true, false),
            (
                false,
                &["--plan", "--mode", "read-only"],
                ReadOnly,
                true,
                false,
            ),
            (true, &["--approve-plan"], Ask, false, true),
            (
                true,
                &["--mode", "auto", "--approve-plan"],
                Auto,
                false,
                true,
            ),
        ] {
            requested(resume, flags, |_, options| {
                assert_eq!(
                    (options.mode, options.plan, options.approve_plan),
                    (mode, plan, approval),
                    "{flags:?}"
                );
            })?;
        }
        Ok(())
    }

    #[test]
    fn project_writes_require_an_explicit_mode() -> Result {
        use ievolve_runtime::Writes;
        for flags in [&[][..], &["--sandbox"], &["--mode", "read-only"]] {
            assert!(requested(false, flags, |_, options| matches!(
                options.writes,
                Writes::Disabled
            ))?);
            let denied = [flags, &["--deny-write", "deploy"]].concat();
            assert!(requested(false, &denied, |_, _| ()).is_err());
        }
        let flags = ["--mode", "auto", "--deny-write", "deploy"];
        assert!(requested(false, &flags, |_, options| matches!(
            options.writes,
            Writes::Project { denied } if denied == [Path::new("deploy")]
        ))?);
        for path in ["", "../other", "/etc", "--plan"] {
            let flags = ["--mode", "auto", "--deny-write", path];
            assert!(requested(false, &flags, |_, _| ()).is_err(), "{path:?}");
        }
        Ok(())
    }

    #[test]
    fn ambiguous_permissions_are_rejected() {
        for flags in [
            &["--mode", "unsafe"][..],
            &["--mode", "ask", "--mode", "auto"],
            &["--mode", "ask", "--permission-mode", "auto"],
            &["--sandbox", "--mode", "read-only"],
            &["--mode", "ask", "--sandbox"],
            &["--sandbox", "--sandbox"],
            &["--plan", "--plan"],
            &["--plan", "--approve-plan"],
            &["--permission-mode", "plan", "--approve-plan"],
            &["--approve-plan", "--approve-plan"],
            &["--approve-plan", "--mode", "read-only"],
        ] {
            assert!(requested(true, flags, |_, _| ()).is_err(), "{flags:?}");
        }
        assert!(requested(false, &["--approve-plan"], |_, _| ()).is_err());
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
}
