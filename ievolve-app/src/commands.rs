//! The shell checks each caller and delegates project operations to the runtime.

use ievolve_runtime::{
    CloudAccess, Refusal,
    desktop::{
        Action, ActionResult, ApprovalRequest, Desktop, DiffArgs, DiffLine, HomeArgs, LogLine,
        Page, PageArgs, Preflight, Project, Sequence, SessionArgs, SessionEvent, SessionView,
        Snapshot,
    },
};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, mpsc};
use tauri::{AppHandle, Manager, Runtime, State, WebviewWindow};

use crate::{
    main_window::{self, APPROVAL, MAIN, SPLASH, TRAY},
    startup::{self, Step},
    tray,
};

/// The first paint and later language changes share this main-only signal.
#[tauri::command]
pub fn ui_ready<R: Runtime>(app: AppHandle<R>, locale: Option<String>) {
    if let Some(locale) = locale {
        tray::set_language(&app, &locale);
    }
    startup::advance(&app, Step::UiReady);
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
pub fn show_main<R: Runtime>(window: WebviewWindow<R>) {
    let _ = window.hide();
    startup::advance(window.app_handle(), Step::Reopen);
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

#[tauri::command]
pub fn quit<R: Runtime>(app: AppHandle<R>, exit: State<'_, Exit<R>>) {
    (exit.0)(&app);
}

fn refused(code: &str) -> Refusal {
    Refusal {
        code: code.to_owned(),
        details: Default::default(),
    }
}

async fn worker<T: Send + 'static>(
    task: impl FnOnce(Desktop) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    tauri::async_runtime::spawn_blocking(move || {
        static CLIENT: std::sync::OnceLock<Desktop> = std::sync::OnceLock::new();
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
    Projects,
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
    Projects(Snapshot<Vec<Project>>),
    Home(Snapshot<Preflight>),
    Session(Box<Snapshot<SessionView>>),
    Diff(Snapshot<Page<DiffLine>>),
    Output(Snapshot<Page<String>>),
    Log(Snapshot<Page<LogLine>>),
    Approval(Box<Snapshot<Option<ApprovalRequest>>>),
}

#[derive(Default)]
pub struct Approvals(Mutex<Vec<(ApprovalRequest, mpsc::Sender<bool>)>>);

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
        Request::Approval => {
            let entries = approvals
                .0
                .lock()
                .map_err(|_| refused("runtime_unavailable"))?;
            Ok(View::Approval(Box::new(Snapshot {
                seq: Sequence::try_from(0).map_err(refused)?,
                data: entries.first().map(|(request, _)| request.clone()),
            })))
        }
        _ if window.label() != MAIN => Err(refused("main_window_required")),
        Request::Projects => worker(|desktop| desktop.projects().map(View::Projects)).await,
        Request::Home(args) => worker(move |desktop| desktop.home(args).map(View::Home)).await,
        Request::Session(args) => {
            worker(move |desktop| desktop.session(&args.id).map(Box::new).map(View::Session)).await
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
    worker(move |desktop| Ok(desktop.act(action))).await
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
    let mut entries = approvals
        .0
        .lock()
        .map_err(|_| refused("runtime_unavailable"))?;
    // Only Rust can create a pending request. Take it under the same lock
    // that matches all three identifiers, before notifying its waiter.
    let Some(index) = entries.iter().position(|(prompt, _)| {
        prompt.session == answer.id && prompt.id == answer.request && prompt.digest == answer.digest
    }) else {
        return Ok(ActionResult::Stale);
    };
    let (_, sender) = entries.remove(index);
    if sender.send(answer.allow).is_err() {
        return Ok(ActionResult::Stale);
    }
    Ok(ActionResult::Done { session: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::mock_builder;

    #[test]
    fn a_prompt_can_only_be_consumed_once_across_windows() -> Result<(), Box<dyn std::error::Error>>
    {
        let app = crate::configure(mock_builder(), |_| {}).build(tauri::generate_context!())?;
        let open =
            |label| tauri::WebviewWindowBuilder::new(&app, label, Default::default()).build();
        let main = open(MAIN)?;
        let panel = open(APPROVAL)?;
        let pending = app.state::<Approvals>();
        let (sender, receiver) = mpsc::channel();
        let request = ApprovalRequest {
            id: "request".into(),
            digest: "bound".into(),
            session: "task".into(),
            who: "native".into(),
            task: "review".into(),
            title: "check".into(),
            short: "run".into(),
            facts: vec![],
            claim: String::new(),
        };
        pending
            .0
            .lock()
            .map_err(|_| "lock failed")?
            .push((request, sender));
        let submit = |window, digest: &str, allow| {
            tauri::async_runtime::block_on(approve(
                window,
                app.state(),
                Answer {
                    id: "task".into(),
                    request: "request".into(),
                    digest: digest.into(),
                    allow,
                },
            ))
        };
        assert!(matches!(
            submit(main.clone(), "changed", true)?,
            ActionResult::Stale
        ));
        assert!(receiver.try_recv().is_err());
        assert!(matches!(
            submit(panel, "bound", false)?,
            ActionResult::Done { .. }
        ));
        assert!(!receiver.try_recv()?);
        assert!(matches!(submit(main, "bound", true)?, ActionResult::Stale));
        assert!(receiver.try_recv().is_err());
        Ok(())
    }
}
