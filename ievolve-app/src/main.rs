// Do not open a console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod main_window;
mod startup;
mod tray;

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
        .invoke_handler(tauri::generate_handler![
            commands::ui_ready,
            commands::show_splash,
            commands::splash_finished,
            commands::show_main,
            commands::show_approval,
            commands::dismiss,
            commands::quit,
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
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            (MAIN | APPROVAL | TRAY, WindowEvent::CloseRequested { api, .. }) => {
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
        .run(tauri::generate_context!())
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
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: page.parse().map_err(|_| "bad test url")?,
            body,
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        };
        get_ipc_response(window, request)
            .map(|_| ())
            .map_err(|e| e.to_string())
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

        call(&main, "ui_ready", APP)?;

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
        for window in [&main, &other, &approval, &splash, &tray] {
            for (cmd, labels) in [
                ("ui_ready", &["main"][..]),
                ("show_splash", &["splash"]),
                ("splash_finished", &["splash"]),
                ("show_main", &["approval", "tray"]),
                ("show_approval", &["main", "tray"]),
                ("dismiss", &["approval", "tray"]),
                ("quit", &["tray"]),
                ("plugin:window|show", &[]),
                ("plugin:window|destroy", &[]),
                ("plugin:webview|create_webview_window", &[]),
            ] {
                for page in [APP, "https://example.com"] {
                    let result = call(window, cmd, page);
                    let allowed = page == APP && labels.contains(&window.label());
                    assert!(
                        if allowed {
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
}
