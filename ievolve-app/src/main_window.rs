//! Creates the main window and decides when it appears.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use tauri::{
    AppHandle, Manager, Runtime, Url, WebviewWindowBuilder,
    webview::{NewWindowResponse, PermissionResponse},
};

const LABEL: &str = "main";

/// The window must open even if the UI never reports back.
const GIVE_UP_AFTER: Duration = Duration::from_secs(8);

/// Keeps the webview off the network. Refusing a navigation is not enough: WebView2
/// sends the request before it asks, so a link in untrusted text could leak data.
fn browser_args(dev_server: Option<&Url>) -> String {
    let dev_host = dev_server
        .and_then(Url::host_str)
        .map(|host| format!(", EXCLUDE {host}"))
        .unwrap_or_default();
    [
        // What wry passes by default. Setting any argument replaces it.
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        // Without this, WebView2 fetches its own settings from config.edge.skype.com.
        "--disable-background-networking",
        // A proxy would resolve names itself and get around the rule below.
        "--no-proxy-server",
        &format!(r#"--host-resolver-rules="MAP * ~NOTFOUND{dev_host}""#),
    ]
    .join(" ")
}

#[derive(Default)]
pub struct Shown(AtomicBool);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == LABEL)
        .ok_or(tauri::Error::WindowNotFound)?;
    let dev_server = app
        .config()
        .build
        .dev_url
        .clone()
        .filter(|_| tauri::is_dev());

    WebviewWindowBuilder::from_config(app, config)?
        .additional_browser_args(&browser_args(dev_server.as_ref()))
        // The page shows untrusted text, so a link must never replace the app or open a window.
        .on_navigation(move |url| is_app_page(url, dev_server.as_ref()))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_permission_request(|_, _| PermissionResponse::Deny)
        // Reload, print, find and the like make no sense in the app. Developers keep them.
        .browser_accelerator_keys(cfg!(debug_assertions))
        .general_autofill_enabled(false)
        .build()?;

    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(GIVE_UP_AFTER);
        show_once(&app);
    });
    Ok(())
}

/// Shows the window the first time it is called. Later calls do nothing, so a
/// page reload does not pull the window to the front.
pub fn show_once<R: Runtime>(app: &AppHandle<R>) {
    if !app.state::<Shown>().0.swap(true, Ordering::Relaxed) {
        focus(app);
    }
}

pub fn focus<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Pages bundled with the app, or the dev server while developing.
fn is_app_page(url: &Url, dev_server: Option<&Url>) -> bool {
    let bundled = match url.scheme() {
        "http" | "https" => url.host_str() == Some("tauri.localhost") && url.port().is_none(),
        "tauri" => url.host_str() == Some("localhost"),
        _ => false,
    };
    bundled || dev_server.is_some_and(|dev| dev.origin() == url.origin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_app_pages_can_be_opened() -> Result<(), Box<dyn std::error::Error>> {
        let dev: Url = "http://localhost:5183/".parse()?;
        let check = |url: &str, dev| url.parse().map(|url| is_app_page(&url, dev));

        assert!(check("http://tauri.localhost/index.html#/settings", None)?);
        assert!(check("tauri://localhost/", None)?);
        assert!(check("http://localhost:5183/index.html", Some(&dev))?);

        for url in [
            "http://localhost:5183/",
            "https://example.com/",
            "http://tauri.localhost.example.com/",
            "http://tauri.localhost:8080/",
            "http://user@example.com/tauri.localhost",
            "file:///C:/Windows/win.ini",
            "data:text/html,hello",
            "javascript:alert(1)",
            "about:blank",
        ] {
            assert!(!check(url, None)?, "{url}");
        }
        assert!(!check("http://localhost:3000/", Some(&dev))?);
        Ok(())
    }
}
