//! Creates each window under the same network, navigation and permission policy.

use tauri::{
    AppHandle, Manager, Runtime, Url, WebviewWindowBuilder,
    webview::{NewWindowResponse, PermissionResponse},
};

pub const MAIN: &str = "main";
pub const SPLASH: &str = "splash";
pub const APPROVAL: &str = "approval";
pub const TRAY: &str = "tray";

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

pub fn create(app: &AppHandle, label: &str) -> tauri::Result<()> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == label)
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

    Ok(())
}

pub fn focus<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<()> {
    let window = app
        .get_webview_window(label)
        .ok_or(tauri::Error::WindowNotFound)?;
    // WebView2 can continue polling while its native window is hidden. Start
    // a new review only on reopen, never when refocusing a visible request.
    if label == APPROVAL && !window.is_visible()? {
        window.eval("window.dispatchEvent(new Event('ievolve-panel-open'))")?;
    }
    window.show()?;
    if label == MAIN {
        window.unminimize()?;
    }
    window.set_focus()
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
    fn only_the_dev_host_gets_a_resolver_exception() -> Result<(), Box<dyn std::error::Error>> {
        let dev = Url::parse("http://localhost:5183/")?;
        let bundled = browser_args(None);
        assert!(bundled.contains(r#"--host-resolver-rules="MAP * ~NOTFOUND""#));
        assert!(bundled.contains("--disable-background-networking"));
        assert!(bundled.contains("--no-proxy-server"));
        assert!(!bundled.contains("EXCLUDE"));
        assert!(browser_args(Some(&dev)).contains("EXCLUDE localhost"));
        Ok(())
    }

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
