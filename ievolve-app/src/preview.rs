//! Unprivileged, static view of the host's normalized page. No server URL enters WebView2.
use ievolve_runtime::{Refusal, desktop::LocalPage};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use tauri::{
    AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder,
    webview::{NewWindowResponse, PermissionResponse},
};

fn failed<T>(_: T) -> Refusal {
    Refusal {
        code: "preview_window".into(),
        details: Default::default(),
    }
}

#[derive(Default)]
pub struct State(Mutex<Option<Arc<Window>>>);

pub struct Window {
    pub page: LocalPage,
    label: String,
    _directory: tempfile::TempDir,
}

fn allowed(url: &tauri::Url, dev: Option<&tauri::Url>) -> bool {
    url.path() == "/preview.html"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && (matches!(url.scheme(), "http" | "https")
            && url.host_str() == Some("tauri.localhost")
            && url.port().is_none()
            || url.scheme() == "tauri" && url.host_str() == Some("localhost")
            || dev.is_some_and(|d| d.origin() == url.origin()))
}

pub fn show<R: Runtime>(app: &AppHandle<R>, page: LocalPage) -> Result<(), Refusal> {
    let dir = tempfile::Builder::new()
        .prefix("preview-")
        .tempdir()
        .map_err(failed)?;
    let label = dir
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| failed(()))?
        .to_owned();
    let dev = app
        .config()
        .build
        .dev_url
        .clone()
        .filter(|_| tauri::is_dev());
    let mut args = String::from(
        "--disable-background-networking --no-proxy-server --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --host-resolver-rules=\"MAP * ~NOTFOUND",
    );
    if let Some(host) = dev.as_ref().and_then(tauri::Url::host_str) {
        args.push_str(", EXCLUDE ");
        args.push_str(host);
    }
    args.push('"');
    let data = serde_json::to_string(&page.nodes).map_err(failed)?;
    let setup = format!("({})({data})", include_str!("preview.js"));
    let (send, receive) = mpsc::channel();
    let view =
        WebviewWindowBuilder::new(app, label.clone(), WebviewUrl::App("preview.html".into()))
            .title("iEvolve · Preview / 网页预览")
            .inner_size(780., 600.)
            .visible(false)
            .data_directory(dir.path().to_owned())
            .additional_browser_args(&args)
            .disable_drag_drop_handler()
            .browser_accelerator_keys(false)
            .general_autofill_enabled(false)
            .on_navigation(move |url| allowed(url, dev.as_ref()))
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_permission_request(|_, _| PermissionResponse::Deny)
            .on_download(|_, _| false)
            .on_page_load(move |window, event| {
                if event.event() == tauri::webview::PageLoadEvent::Finished {
                    let tx = send.clone();
                    let _ = window.eval_with_callback(&setup, move |v| {
                        let _ = tx.send(v);
                    });
                }
            })
            .build()
            .map_err(failed)?;
    if !matches!(receive.recv_timeout(Duration::from_secs(8)),Ok(r) if r=="true")
        || view.show().is_err()
    {
        let _ = view.destroy();
        return Err(failed(()));
    }
    let old = app
        .state::<State>()
        .0
        .lock()
        .map_err(failed)?
        .replace(Arc::new(Window {
            page,
            label,
            _directory: dir,
        }));
    if let Some(old) = old
        && let Some(previous) = app.get_webview_window(&old.label)
    {
        let _ = previous.destroy();
    }
    let _ = view.set_focus();
    Ok(())
}

pub fn selection<R: Runtime>(app: &AppHandle<R>) -> Result<Option<(Arc<Window>, usize)>, Refusal> {
    let window = app.state::<State>().0.lock().map_err(failed)?.clone();
    let Some(window) = window else {
        return Ok(None);
    };
    let Some(view) = app.get_webview_window(&window.label) else {
        return Ok(None);
    };
    let (tx, rx) = mpsc::channel();
    view.eval_with_callback(
        "Number(document.querySelector('[data-picked]')?.dataset.index || 0)",
        move |result| {
            let _ = tx.send(result);
        },
    )
    .map_err(failed)?;
    let selected = rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(failed)?
        .parse::<usize>()
        .map_err(failed)?;
    let state = app.state::<State>();
    if !state
        .0
        .lock()
        .map_err(failed)?
        .as_ref()
        .is_some_and(|w| Arc::ptr_eq(&window, w))
    {
        return Ok(None);
    }
    Ok(Some((window, selected)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_view_cannot_navigate_to_a_server_or_a_privileged_page()
    -> Result<(), Box<dyn std::error::Error>> {
        assert!(super::allowed(
            &"http://tauri.localhost/preview.html".parse()?,
            None
        ));
        for url in [
            "http://tauri.localhost/",
            "http://tauri.localhost/approval.html",
            "http://127.0.0.1:8080/preview.html",
            "http://tauri.localhost/preview.html?bad",
            "https://example.org/preview.html",
            "file:///preview.html",
        ] {
            assert!(!super::allowed(&url.parse()?, None));
        }
        Ok(())
    }
}
