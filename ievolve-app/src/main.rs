// Do not open a console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser;
mod commands;
mod main_window;
mod notifications;
mod preview;
mod startup;
mod tray;
mod updates;

use main_window::{APPROVAL, MAIN, SPLASH, TRAY};
use startup::Step;
use std::time::Instant;
use tauri::{AppHandle, Builder, Manager, Runtime, WindowEvent};

/// Everything the real app and the tests share.
fn configure<R: Runtime>(builder: Builder<R>, exit: fn(&AppHandle<R>)) -> Builder<R> {
    builder
        .manage(startup::Startup::default())
        .manage(tray::Language::default())
        .manage(commands::Exit(exit))
        .manage(commands::Dispatch::default())
        .manage(commands::Approvals::default())
        .manage(preview::State::default())
        .manage(browser::State::default())
        .invoke_handler(tauri::generate_handler![
            commands::ui_ready,
            commands::show_splash,
            commands::splash_finished,
            commands::show_main,
            commands::show_approval,
            commands::dismiss,
            commands::quit,
            commands::load_view,
            commands::act,
            commands::follow_session,
            commands::side_browser,
            commands::approve,
        ])
}

fn main() -> Result<(), tauri::Error> {
    let started = Instant::now();
    configure(Builder::default(), |app| app.exit(0))
        // Has to be the first plugin, so a second launch stops before doing anything else.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            startup::advance(app, Step::Reopen);
        }))
        .setup(move |app| {
            let app = app.handle();
            main_window::create(app, MAIN)?;
            startup::watchdog(app.clone(), started);
            if main_window::create(app, SPLASH).is_err() {
                startup::advance(app, Step::SplashFinished);
            }
            main_window::create(app, APPROVAL)?;
            main_window::create(app, TRAY)?;
            tray::create(app)?;
            startup::advance(app, Step::Created);
            commands::check_for_updates();
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            (MAIN, WindowEvent::Focused(false))
                if window.state::<commands::Approvals>().approval().is_some() =>
            {
                let _ = main_window::focus(window.app_handle(), APPROVAL);
            }
            (MAIN, WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let _ = window.hide();
                commands::close_main(window.app_handle());
            }
            (APPROVAL | TRAY, WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let _ = window.hide();
            }
            (SPLASH, WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                startup::advance(window.app_handle(), Step::SplashFinished);
            }
            (TRAY, WindowEvent::Focused(false)) => {
                let _ = window.hide();
            }
            _ => {}
        })
        .build(tauri::generate_context!())?
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<browser::State>().shutdown();
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use tauri::{
        Manager, WebviewWindow, WebviewWindowBuilder,
        ipc::{CallbackFn, InvokeBody},
        test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
        webview::InvokeRequest,
    };

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// Calls a command the way the page does, through the real permission files.
    fn call(window: &WebviewWindow<MockRuntime>, cmd: &str, page: &str) -> Result<(), String> {
        invoke(window, cmd, page, InvokeBody::default())
    }

    fn invoke(
        window: &WebviewWindow<MockRuntime>,
        cmd: &str,
        page: &str,
        body: InvokeBody,
    ) -> Result<(), String> {
        response(window, cmd, page, body).map(|_| ())
    }

    fn response(
        window: &WebviewWindow<MockRuntime>,
        cmd: &str,
        page: &str,
        body: InvokeBody,
    ) -> Result<tauri::ipc::InvokeResponseBody, String> {
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: page.parse().map_err(|_| "bad test url")?,
            body,
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        };
        get_ipc_response(window, request).map_err(|e| e.to_string())
    }

    #[test]
    fn only_main_can_select_native_labels_before_the_tray_exists() -> Outcome {
        let app = super::configure(mock_builder(), |_| {}).build(tauri::generate_context!())?;
        let main = WebviewWindowBuilder::new(&app, "main", Default::default()).build()?;
        let tray = WebviewWindowBuilder::new(&app, "tray", Default::default()).build()?;
        let language = app.state::<super::tray::Language>();
        let select = |window: &WebviewWindow<MockRuntime>, locale: &str| {
            let mut body = InvokeBody::default();
            if let InvokeBody::Json(params) = &mut body {
                params["locale"] = locale.into();
            }
            invoke(window, "ui_ready", "http://tauri.localhost", body)
        };
        assert_eq!(language.menu(), ("打开主窗口", "退出"));
        select(&main, "en")?;
        assert_eq!(language.menu(), ("Open main window", "Quit"));
        assert!(select(&tray, "zh-CN").is_err());
        select(&main, "unknown")?;
        call(&main, "ui_ready", "http://tauri.localhost")?;
        assert_eq!(language.menu(), ("Open main window", "Quit"));
        select(&main, "zh-CN")?;
        assert_eq!(language.menu(), ("打开主窗口", "退出"));
        Ok(())
    }

    #[test]
    fn only_granted_commands_run() -> Outcome {
        const APP: &str = "http://tauri.localhost";
        let app = super::configure(mock_builder(), |_| {}).build(tauri::generate_context!())?;
        let main = WebviewWindowBuilder::new(&app, "main", Default::default()).build()?;
        let other = WebviewWindowBuilder::new(&app, "other", Default::default()).build()?;

        let name: Option<String> =
            response(&main, "ui_ready", APP, InvokeBody::default())?.deserialize()?;
        if let Some(name) = name {
            assert!(std::env::var("USERNAME").is_ok_and(|value| value.trim() == name));
        }

        for (window, cmd, page) in [
            (&other, "ui_ready", APP),
            (&main, "ui_ready", "https://example.com"),
            (&main, "plugin:window|set_title", APP),
            (&main, "plugin:webview|create_webview_window", APP),
        ] {
            let error = call(window, cmd, page).err().unwrap_or_default();
            assert!(
                error.contains("not allowed"),
                "{cmd} from {page} in {}: {error:?}",
                window.label()
            );
        }

        let approval = WebviewWindowBuilder::new(&app, "approval", Default::default()).build()?;
        let splash = WebviewWindowBuilder::new(&app, "splash", Default::default()).build()?;
        let tray = WebviewWindowBuilder::new(&app, "tray", Default::default()).build()?;
        let preview = WebviewWindowBuilder::new(&app, "preview", Default::default()).build()?;
        for window in [&main, &other, &approval, &splash, &tray, &preview] {
            for (cmd, labels) in [
                ("ui_ready", &["main"][..]),
                ("show_splash", &["splash"]),
                ("splash_finished", &["splash"]),
                ("show_main", &["approval", "tray"]),
                ("show_approval", &["main", "tray"]),
                ("dismiss", &["approval", "tray"]),
                ("quit", &["tray"]),
                ("load_view", &["main", "approval", "tray"]),
                ("follow_session", &["main"]),
                ("side_browser", &["main"]),
                ("act", &["main"]),
                ("approve", &["main", "approval", "tray"]),
                ("plugin:window|show", &[]),
                ("plugin:window|destroy", &[]),
                ("plugin:webview|create_webview_window", &[]),
            ] {
                for page in [APP, "https://example.com"] {
                    let body = match cmd {
                        "load_view" => serde_json::json!({"request":{"view":"approval"}}),
                        "follow_session" => serde_json::json!({"id":"invalid", "after":0}),
                        "side_browser" => serde_json::json!({"request":{"kind":"close","id":42}}),
                        "act" => serde_json::json!({"action":{"type":"interrupt","id":"unknown"}}),
                        "approve" => {
                            serde_json::json!({"answer":{"id":"s","request":"r","digest":"d","allow":true}})
                        }
                        _ => serde_json::json!({}),
                    };
                    let result = invoke(window, cmd, page, InvokeBody::Json(body));
                    let allowed = page == APP && labels.contains(&window.label());
                    assert!(
                        if allowed && cmd == "follow_session" {
                            result
                                .as_ref()
                                .is_err_and(|e| e.contains("session_missing"))
                        } else if allowed {
                            result.is_ok()
                        } else {
                            result.as_ref().is_err_and(|e| e.contains("not allowed"))
                        },
                        "{cmd} from {page} in {}: {result:?}",
                        window.label()
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_host_can_supply_an_approval_and_auxiliary_windows_cannot_list_projects() -> Outcome
    {
        use serde_json::{Value, json};
        const APP: &str = "http://tauri.localhost";
        let app = super::configure(mock_builder(), |_| {}).build(tauri::generate_context!())?;
        for label in ["approval", "tray", "main"] {
            let window = WebviewWindowBuilder::new(&app, label, Default::default()).build()?;
            let send = |cmd, params| response(&window, cmd, APP, InvokeBody::Json(params));
            if label != "main" {
                let error = send(
                    "load_view",
                    json!({"request":{"view":"projects"},"label":"main"}),
                )
                .err()
                .ok_or("catalog exposed")?;
                assert!(error.contains("main_window_required"));
                for request in [
                    json!({"view":"preferences"}),
                    json!({"view":"updates","args":{"project":"private"}}),
                    json!({"view":"userData"}),
                    json!({"view":"previewPick","args":{"project":"private"}}),
                    json!({"view":"projectSettings","args":{"project":"private"}}),
                    json!({"view":"nativeConnections","args":{"project":"private"}}),
                    json!({"view":"composer","args":{"project":"private","files":true}}),
                    json!({"view":"overview"}),
                    json!({"view":"evidence","args":{"id":"private"}}),
                    json!({"view":"comparison","args":{"project":"private"}}),
                    json!({"view":"projectAccess","args":{"project":"private"}}),
                    json!({"view":"equipment","args":{"project":"private"}}),
                    json!({"view":"knowledge","args":{"project":"private"}}),
                    json!({"view":"knowledgeReview","args":{"project":"private"}}),
                ] {
                    let error = send("load_view", json!({"request":request,"label":"main"}))
                        .err()
                        .ok_or("monitor exposed")?;
                    assert!(error.contains("main_window_required"));
                }
            }
            let activity = send(
                "load_view",
                json!({"request":{"view":"tray"},"label":"tray"}),
            );
            if label == "tray" {
                let empty: Value = activity?.deserialize()?;
                assert_eq!(empty, json!({"seq":0,"data":[]}));
            } else {
                assert!(
                    activity
                        .err()
                        .is_some_and(|e| e.contains("tray_window_required"))
                );
            }
            let request = json!({"request":{"view":"approval"}});
            let snapshot: Value = send("load_view", request)?.deserialize()?;
            assert_eq!(snapshot, json!({"seq":0,"data":null}));
            let mut answer = json!({"id":"s","request":"r","digest":"d","allow":true});
            let stale: Value = send("approve", json!({"answer":answer}))?.deserialize()?;
            assert_eq!(stale, json!({"kind":"stale"}));
            answer["command"] = "untrusted".into();
            assert!(send("approve", json!({"answer":answer})).is_err());
            if label == "main" {
                for field in ["key", "path", "url"] {
                    let forged = json!({"action":{"type":"projectSetting","project":"private","revision":"old","change":{"op":"importKey",(field):"fake"}}});
                    assert!(send("act", forged).is_err());
                    let forged = json!({"action":{"type":"nativeConnection","project":"private","revision":"old","provider":"deepseek","op":"import",(field):"fake"}});
                    assert!(send("act", forged).is_err());
                }
                answer["type"] = "approve".into();
                let refused: Value = send("act", json!({"action":answer}))?.deserialize()?;
                assert_eq!(refused["kind"], "refused");
                assert!(
                    send(
                        "follow_session",
                        json!({"id":"s","after":9007199254740992_u64})
                    )
                    .is_err()
                );
            }
        }
        Ok(())
    }
}
