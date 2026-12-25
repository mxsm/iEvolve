// Do not open a console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod main_window;

use tauri::{Builder, Runtime};

/// Everything the real app and the tests share.
fn configure<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
        .manage(main_window::Shown::default())
        .invoke_handler(tauri::generate_handler![commands::ui_ready])
}

fn main() -> Result<(), tauri::Error> {
    configure(Builder::default())
        // Has to be the first plugin, so a second launch stops before doing anything else.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            main_window::focus(app);
        }))
        .setup(|app| {
            main_window::create(app.handle())?;
            Ok(())
        })
        .run(tauri::generate_context!())
}

#[cfg(test)]
mod tests {
    use tauri::{
        WebviewWindow, WebviewWindowBuilder,
        ipc::{CallbackFn, InvokeBody},
        test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
        webview::InvokeRequest,
    };

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// Calls a command the way the page does, through the real permission files.
    fn call(window: &WebviewWindow<MockRuntime>, cmd: &str, page: &str) -> Result<(), String> {
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: page.parse().map_err(|_| "bad test url")?,
            body: InvokeBody::default(),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        };
        get_ipc_response(window, request)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    #[test]
    fn only_granted_commands_run() -> Outcome {
        const APP: &str = "http://tauri.localhost";
        let app = super::configure(mock_builder()).build(tauri::generate_context!())?;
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
        Ok(())
    }
}
