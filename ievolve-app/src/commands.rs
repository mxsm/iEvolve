//! The shell checks each caller and delegates project operations to the runtime.

use ievolve_runtime::{
    CloudAccess, Refusal,
    desktop::{
        Action, ActionResult, ApprovalRequest, ComparisonArgs, ComparisonView, DeliveryEvidence,
        Desktop, DiffArgs, DiffLine, Equipment, HomeArgs, KnowledgeArgs, LogLine, Overview, Page,
        PageArgs, Preflight, Project, ProjectAccess, ProjectKnowledge, ProjectSettings, Sequence,
        SessionArgs, SessionEvent, SessionView, SharedPreferences, Snapshot, UserData,
    },
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, State, WebviewWindow};

use crate::{
    main_window::{self, APPROVAL, MAIN, SPLASH, TRAY},
    startup::{self, Step},
    tray,
};

#[tauri::command]
pub async fn side_browser(
    state: State<'_, crate::browser::State>,
    request: crate::browser::Request,
) -> Result<Option<crate::browser::Frame>, &'static str> {
    let browser = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || browser.handle(request))
        .await
        .map_err(|_| "failed")?
}

// The environment supplies a display label only. Never use it to authorize actions.
fn sidebar_name(value: &str) -> Option<String> {
    let name = value.trim();
    if name.is_empty()
        || name.chars().count() > 64
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(name.to_owned())
}

/// The first paint and later language changes share this main-only signal.
#[tauri::command]
pub fn ui_ready<R: Runtime>(app: AppHandle<R>, locale: Option<String>) -> Option<String> {
    if let Some(locale) = locale {
        tray::set_language(&app, &locale);
    }
    startup::advance(&app, Step::UiReady);
    sidebar_name(&std::env::var("USERNAME").ok()?)
}

// The general window show/close permissions also accept other window labels.
// Keep the small webviews limited to these fixed targets and their own handles.
#[tauri::command]
pub fn show_splash<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    main_window::focus(&app, SPLASH).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn splash_finished<R: Runtime>(app: AppHandle<R>) {
    startup::advance(&app, Step::SplashFinished);
}

#[tauri::command]
pub fn show_main<R: Runtime>(
    window: WebviewWindow<R>,
    route: Option<String>,
) -> Result<(), Refusal> {
    let app = window.app_handle();
    if let Some(route) = route {
        if window.label() != TRAY || !tray_route(&route, &activity(app)?.data) {
            return Err(refused("window_denied"));
        }
        let main = app
            .get_webview_window(MAIN)
            .ok_or_else(|| refused("window_denied"))?;
        let value = serde_json::to_string(&route).map_err(|_| refused("window_denied"))?;
        main.eval(format!("location.hash={value}"))
            .map_err(|_| refused("window_denied"))?;
    }
    let _ = window.hide();
    startup::advance(app, Step::Reopen);
    Ok(())
}

#[tauri::command]
pub fn show_approval<R: Runtime>(window: WebviewWindow<R>) -> Result<(), String> {
    main_window::focus(window.app_handle(), APPROVAL).map_err(|e| e.to_string())?;
    if window.label() == TRAY {
        let _ = window.hide();
    }
    Ok(())
}

#[tauri::command]
pub fn dismiss<R: Runtime>(window: WebviewWindow<R>) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

/// The test runtime has no process to exit.
pub struct Exit<R: Runtime>(pub fn(&AppHandle<R>));

use ievolve_runtime::desktop::TrayTask;
use std::sync::RwLock;
static CLIENT: std::sync::OnceLock<Desktop> = std::sync::OnceLock::new();

#[derive(Default)]
pub struct Dispatch(RwLock<bool>);

fn activity<R: Runtime>(app: &AppHandle<R>) -> Result<Snapshot<Vec<TrayTask>>, Refusal> {
    match CLIENT.get() {
        Some(client) => client
            .clone()
            .with_prompts(app.state::<Approvals>().inner().clone())
            .tray(),
        None => Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: vec![],
        }),
    }
}

fn tray_route(route: &str, active: &[TrayTask]) -> bool {
    route == "/monitor"
        || active.iter().any(|task| {
            if task.comparison {
                route == "/monitor/compare"
            } else {
                route.strip_prefix("/session/") == Some(task.id.as_str())
            }
        })
}

#[tauri::command]
pub async fn quit<R: Runtime>(app: AppHandle<R>) -> Result<(), Refusal> {
    tauri::async_runtime::spawn_blocking(move || exit_if_ready(&app, false))
        .await
        .map_err(|_| refused("session_busy"))?
}

pub fn close_main<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if CloudAccess::system()
            .ok()
            .and_then(|access| access.preferences().ok())
            .is_some_and(|p| !p.close_to_tray)
        {
            let _ = exit_if_ready(&app, true);
        }
    });
}

pub fn request_exit<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if exit_if_ready(&app, false).is_err() {
            startup::advance(&app, Step::Reopen);
        }
    });
}

fn exit_if_ready<R: Runtime>(app: &AppHandle<R>, closing_window: bool) -> Result<(), Refusal> {
    // Serialize with all operations that can start a controller. Leave an
    // in-flight management review alone until its native decision returns.
    let state = app.state::<Dispatch>();
    let mut exiting = state.0.try_write().map_err(|_| refused("session_busy"))?;
    if *exiting {
        return Ok(());
    }
    if let Some(client) = CLIENT.get() {
        let desktop = client
            .clone()
            .with_prompts(app.state::<Approvals>().inner().clone());
        let english = app
            .state::<tray::Language>()
            .english
            .load(std::sync::atomic::Ordering::Acquire);
        if !desktop.stop_for_exit(|tasks| !closing_window && confirm_exit(tasks, english))? {
            return Ok(());
        }
    }
    *exiting = true;
    (app.state::<Exit<R>>().0)(app);
    Ok(())
}

#[cfg(windows)]
fn confirm_exit(tasks: &[TrayTask], english: bool) -> bool {
    let names = tasks
        .iter()
        .map(|row| format!("{} · {}", row.project, row.name))
        .collect::<Vec<_>>()
        .join("\n");
    let question = if english {
        "Stop these tasks and quit iEvolve?"
    } else {
        "停止以下任务并退出 iEvolve？"
    };
    rfd::MessageDialog::new()
        .set_title("iEvolve")
        .set_description(format!("{question}\n\n{names}"))
        .set_buttons(rfd::MessageButtons::YesNo)
        .set_level(rfd::MessageLevel::Warning)
        .show()
        == rfd::MessageDialogResult::Yes
}

#[cfg(not(windows))]
fn confirm_exit(_: &[TrayTask], _: bool) -> bool {
    false
}

fn refused(code: &str) -> Refusal {
    Refusal {
        code: code.to_owned(),
        details: Default::default(),
    }
}

pub fn check_for_updates() {
    tauri::async_runtime::spawn(async {
        let _ = worker(|d| d.startup_update()).await;
    });
}

async fn worker<T: Send + 'static>(
    task: impl FnOnce(Desktop) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    tauri::async_runtime::spawn_blocking(move || {
        if CLIENT.get().is_none() {
            let access = CloudAccess::system().map_err(|_| refused("runtime_unavailable"))?;
            let _ = CLIENT.set(Desktop::new(access));
        }
        task(
            CLIENT
                .get()
                .ok_or_else(|| refused("runtime_unavailable"))?
                .clone(),
        )
    })
    .await
    .map_err(|_| refused("runtime_unavailable"))?
}

#[derive(Deserialize)]
#[serde(
    tag = "view",
    content = "args",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Request {
    Tray,
    Projects,
    Preferences,
    Updates(KnowledgeArgs),
    UserData,
    ProjectSettings(KnowledgeArgs),
    NativeConnections(KnowledgeArgs),
    PreviewPick(KnowledgeArgs),
    Overview,
    Evidence(SessionArgs),
    Comparison(ComparisonArgs),
    ProjectAccess(KnowledgeArgs),
    Equipment(KnowledgeArgs),
    Knowledge(KnowledgeArgs),
    KnowledgeReview(KnowledgeArgs),
    Composer(ievolve_runtime::desktop::ComposerArgs),
    Home(HomeArgs),
    Session(SessionArgs),
    Log(PageArgs),
    Output(PageArgs),
    Diff(DiffArgs),
    Approval,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum View {
    Tray(Snapshot<Vec<TrayTask>>),
    Projects(Snapshot<Vec<Project>>),
    Preferences(Box<Snapshot<SharedPreferences>>),
    Updates(Snapshot<ievolve_runtime::desktop::UpdateView>),
    UserData(Box<Snapshot<UserData>>),
    ProjectSettings(Box<Snapshot<ProjectSettings>>),
    NativeConnections(Box<Snapshot<ievolve_runtime::desktop::NativeConnections>>),
    PreviewPick(Box<Snapshot<Option<ievolve_runtime::desktop::PreviewElement>>>),
    Overview(Box<Snapshot<Overview>>),
    Evidence(Box<Snapshot<DeliveryEvidence>>),
    Comparison(Box<Snapshot<ComparisonView>>),
    ProjectAccess(Box<Snapshot<ProjectAccess>>),
    Equipment(Box<Snapshot<Equipment>>),
    Knowledge(Box<Snapshot<ProjectKnowledge>>),
    Composer(Box<Snapshot<ievolve_runtime::desktop::ComposerInfo>>),
    Home(Snapshot<Preflight>),
    Session(Box<Snapshot<SessionView>>),
    Diff(Snapshot<Page<DiffLine>>),
    Output(Snapshot<Page<String>>),
    Log(Snapshot<Page<LogLine>>),
    Approval(Box<Snapshot<Option<ApprovalRequest>>>),
}

pub type Approvals = ievolve_runtime::desktop::Prompts;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    id: String,
    request: String,
    digest: String,
    allow: bool,
}

fn prompt_window(label: &str) -> Result<(), Refusal> {
    if matches!(label, MAIN | APPROVAL | TRAY) {
        Ok(())
    } else {
        Err(refused("window_denied"))
    }
}

#[tauri::command]
pub async fn load_view<R: Runtime>(
    window: WebviewWindow<R>,
    request: Request,
    approvals: State<'_, Approvals>,
) -> Result<View, Refusal> {
    prompt_window(window.label())?;
    match request {
        Request::Tray if window.label() == TRAY => {
            let app = window.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || activity(&app).map(View::Tray))
                .await
                .map_err(|_| refused("session_busy"))?
        }
        Request::Tray => Err(refused("tray_window_required")),
        Request::Approval => Ok(View::Approval(Box::new(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: approvals.approval(),
        }))),
        _ if window.label() != MAIN => Err(refused("main_window_required")),
        Request::Projects => {
            let inbox = approvals.inner().clone();
            worker(move |desktop| desktop.with_prompts(inbox).projects().map(View::Projects)).await
        }
        Request::Updates(args) => {
            worker(move |d| d.updates(&args.project).map(View::Updates)).await
        }
        Request::Preferences => {
            worker(|d| d.preferences().map(Box::new).map(View::Preferences)).await
        }
        Request::UserData => worker(|d| d.user_data().map(Box::new).map(View::UserData)).await,
        Request::PreviewPick(args) => {
            let app = window.app_handle().clone();
            worker(move |d| {
                let selected = if let Some((shown, index)) = crate::preview::selection(&app)? {
                    d.preview_pick(&args.project, &shown.page, index)?
                } else {
                    Snapshot {
                        seq: Sequence::try_from(0).map_err(refused)?,
                        data: None,
                    }
                };
                Ok(View::PreviewPick(Box::new(selected)))
            })
            .await
        }
        Request::NativeConnections(args) => {
            worker(move |d| {
                d.native_connections(&args.project)
                    .map(Box::new)
                    .map(View::NativeConnections)
            })
            .await
        }
        Request::ProjectSettings(args) => {
            worker(move |d| {
                d.project_settings(&args.project)
                    .map(Box::new)
                    .map(View::ProjectSettings)
            })
            .await
        }
        Request::Composer(args) => {
            worker(move |desktop| desktop.composer(args).map(Box::new).map(View::Composer)).await
        }
        Request::Home(args) => {
            worker(move |desktop| desktop.configured()?.home(args).map(View::Home)).await
        }
        Request::ProjectAccess(args) => {
            worker(move |desktop| {
                desktop
                    .project_access(&args.project)
                    .map(Box::new)
                    .map(View::ProjectAccess)
            })
            .await
        }
        Request::Equipment(args) => {
            worker(move |desktop| {
                desktop
                    .configured()?
                    .equipment(&args.project)
                    .map(Box::new)
                    .map(View::Equipment)
            })
            .await
        }
        Request::Knowledge(args) => {
            worker(move |desktop| {
                desktop
                    .knowledge(&args.project)
                    .map(Box::new)
                    .map(View::Knowledge)
            })
            .await
        }
        Request::KnowledgeReview(args) => {
            let inbox = approvals.inner().clone();
            worker(move |desktop| {
                desktop
                    .with_prompts(inbox)
                    .knowledge_review(&args.project)
                    .map(Box::new)
                    .map(View::Approval)
            })
            .await
        }
        Request::Comparison(args) => {
            let inbox = approvals.inner().clone();
            worker(move |desktop| {
                desktop
                    .with_prompts(inbox)
                    .configured()?
                    .comparison(&args.project)
                    .map(Box::new)
                    .map(View::Comparison)
            })
            .await
        }
        Request::Overview => {
            let inbox = approvals.inner().clone();
            worker(move |desktop| {
                desktop
                    .with_prompts(inbox)
                    .overview()
                    .map(Box::new)
                    .map(View::Overview)
            })
            .await
        }
        Request::Evidence(args) => {
            let inbox = approvals.inner().clone();
            worker(move |desktop| {
                desktop
                    .with_prompts(inbox)
                    .evidence(&args.id)
                    .map(Box::new)
                    .map(View::Evidence)
            })
            .await
        }
        Request::Session(args) => {
            let inbox = approvals.inner().clone();
            worker(move |desktop| {
                desktop
                    .with_prompts(inbox)
                    .session(&args.id)
                    .map(Box::new)
                    .map(View::Session)
            })
            .await
        }
        Request::Diff(args) => worker(move |desktop| desktop.diff(args).map(View::Diff)).await,
        Request::Output(args) => {
            worker(move |desktop| desktop.output(args).map(View::Output)).await
        }
        Request::Log(args) => worker(move |desktop| desktop.log(args).map(View::Log)).await,
    }
}

#[tauri::command]
pub async fn act<R: Runtime>(
    window: WebviewWindow<R>,
    action: Action,
) -> Result<ActionResult, Refusal> {
    if window.label() != MAIN {
        return Err(refused("main_window_required"));
    }
    if matches!(action, Action::Approve { .. }) {
        return Ok(ActionResult::Refused {
            reason: refused("approval_required"),
        });
    }
    let app = window.app_handle().clone();
    let prompts = app.state::<Approvals>().inner().clone();
    let host = app.clone();
    let inbox = prompts.on_approval(move || {
        let focused = app
            .get_webview_window(MAIN)
            .is_some_and(|main| main.is_focused().unwrap_or(false));
        if !focused {
            let _ = main_window::focus(&app, APPROVAL);
        }
    });
    worker(move |desktop| {
        let gate = host.state::<Dispatch>();
        if let Action::Updates { project, op } = action {
            let desktop = desktop.with_prompts(inbox);
            if op == ievolve_runtime::desktop::UpdateStep::Install {
                let mut closing = gate.0.try_write().map_err(|_| refused("session_busy"))?;
                if *closing || !desktop.tray()?.data.is_empty() {
                    return Err(refused("session_busy"));
                }
                return Ok(desktop
                    .update_action(&project, op, |package| {
                        crate::updates::schedule(&host.config().identifier, package)
                            .map_err(|_| refused("update_failed"))?;
                        *closing = true;
                        (host.state::<Exit<R>>().0)(&host);
                        Ok(())
                    })
                    .unwrap_or_else(|reason| ActionResult::Refused { reason }));
            }
            let closing = gate.0.try_read().map_err(|_| refused("session_busy"))?;
            if *closing {
                return Err(refused("session_busy"));
            }
            return Ok(desktop
                .update_action(&project, op, |_| Err(refused("update_failed")))
                .unwrap_or_else(|reason| ActionResult::Refused { reason }));
        }
        // Changing the desktop-wide boundary must exclude simultaneous launches.
        if matches!(
            action,
            Action::FinishSetup { .. }
                | Action::ReviewFiles { .. }
                | Action::CompleteNativeSetup(_)
        ) {
            let closing = gate.0.try_write().map_err(|_| refused("session_busy"))?;
            if *closing {
                return Err(refused("session_busy"));
            }
            return Ok(desktop.with_prompts(inbox).act(action));
        }
        let closing = gate.0.try_read().map_err(|_| refused("session_busy"))?;
        if *closing {
            return Err(refused("session_busy"));
        }
        let notifier = host.clone();
        let desktop = desktop
            .with_prompts(inbox)
            .with_notifications(move |event| crate::notifications::send(&notifier, event));
        if let Err(reason) = desktop.guard_window(&action) {
            return Ok(ActionResult::Refused { reason });
        }
        match action {
            Action::ChooseProject {} => Ok(desktop
                .choose_project(pick_project)
                .unwrap_or_else(|reason| ActionResult::Refused { reason })),
            Action::OpenPreview {
                project,
                port,
                source_session,
            } => Ok(desktop
                .open_preview(&project, port, source_session.as_deref())
                .and_then(|page| crate::preview::show(&host, page))
                .map(|()| ActionResult::Done { session: None })
                .unwrap_or_else(|reason| ActionResult::Refused { reason })),
            Action::CitePreview { id, revision, text } => {
                let Some((shown, index)) = crate::preview::selection(&host)? else {
                    return Ok(ActionResult::Stale);
                };
                Ok(desktop
                    .configured()?
                    .cite_preview(&id, &shown.page, index, &revision, &text)
                    .unwrap_or_else(|reason| ActionResult::Refused { reason }))
            }
            Action::NativeConnection(change) => Ok(desktop
                .change_connection(change, pick_credential)
                .unwrap_or_else(|reason| ActionResult::Refused { reason })),
            Action::ProjectSetting {
                project,
                revision,
                change,
            } => Ok(desktop
                .change_setting(&project, &revision, change, pick_credential)
                .unwrap_or_else(|reason| ActionResult::Refused { reason })),
            Action::Start { .. }
            | Action::Message { .. }
            | Action::ManageTools { .. }
            | Action::Compare { .. }
            | Action::RecoverTask { .. }
            | Action::TakeOver { .. }
            | Action::Proceed { .. }
            | Action::Queue { send: true, .. } => Ok(desktop.configured()?.act(action)),
            _ => Ok(desktop.act(action)),
        }
    })
    .await
}

fn pick_project() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        rfd::FileDialog::new().pick_folder()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn pick_credential() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        rfd::FileDialog::new()
            .set_title("Choose an API key file")
            .pick_file()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[tauri::command]
pub async fn follow_session<R: Runtime>(
    window: WebviewWindow<R>,
    id: String,
    after: Sequence,
) -> Result<Option<SessionEvent>, Refusal> {
    if window.label() != MAIN {
        return Err(refused("main_window_required"));
    }
    worker(move |desktop| desktop.follow(&id, after)).await
}

#[tauri::command]
pub async fn approve<R: Runtime>(
    window: WebviewWindow<R>,
    approvals: State<'_, Approvals>,
    answer: Answer,
) -> Result<ActionResult, Refusal> {
    prompt_window(window.label())?;
    let inbox = approvals.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        inbox.approve(&answer.id, &answer.request, &answer.digest, answer.allow)
    })
    .await
    .map_err(|_| refused("runtime_unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::mock_builder;

    #[test]
    fn sidebar_name_keeps_short_single_line_labels() {
        assert_eq!(sidebar_name("  林 Chen  ").as_deref(), Some("林 Chen"));
        assert!(sidebar_name(&"名".repeat(64)).is_some());
        assert!(sidebar_name(&"名".repeat(65)).is_none());
        for invalid in ["", " \r\n ", "a\nb", "a\0b", "a\u{202e}b", "a\u{2066}b"] {
            assert!(sidebar_name(invalid).is_none());
        }
    }

    #[test]
    fn a_prompt_can_only_be_consumed_once_across_windows() -> Result<(), Box<dyn std::error::Error>>
    {
        let app = crate::configure(mock_builder(), |_| {}).build(tauri::generate_context!())?;
        let open =
            |label| tauri::WebviewWindowBuilder::new(&app, label, Default::default()).build();
        let main = open(MAIN)?;
        let panel = open(APPROVAL)?;
        let pending = app.state::<Approvals>();
        let (sender, receiver) = std::sync::mpsc::channel();
        let inbox = pending.inner().clone().on_approval(move || {
            let _ = sender.send(());
        });
        let dialog = inbox.dialog("task", "review", Default::default(), false);
        let event = serde_json::from_value(serde_json::json!({
            "ApprovalRequested":{"request":"Run a check","effects":[]}
        }))?;
        let result = std::thread::spawn(move || {
            ievolve_runtime::User::approve(&dialog, &event, Default::default())
        });
        receiver.recv_timeout(std::time::Duration::from_secs(3))?;
        let request = pending.approval().ok_or("missing prompt")?;
        let submit = |window, digest: &str, allow| {
            tauri::async_runtime::block_on(approve(
                window,
                app.state(),
                Answer {
                    id: "task".into(),
                    request: request.id.clone(),
                    digest: digest.into(),
                    allow,
                },
            ))
        };
        assert!(matches!(
            submit(main.clone(), "changed", true)?,
            ActionResult::Stale
        ));
        assert!(!result.is_finished());
        assert!(matches!(
            submit(panel, &request.digest, false)?,
            ActionResult::Done { .. }
        ));
        assert_eq!(
            result.join().map_err(|_| "dialog failed")??,
            Some(ievolve_runtime::ApprovalReply::Refuse(None))
        );
        assert!(matches!(
            submit(main, &request.digest, true)?,
            ActionResult::Stale
        ));
        assert!(pending.approval().is_none());
        Ok(())
    }
}
