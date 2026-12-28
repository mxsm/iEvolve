//! Opt-in WebView2 experiment. No production handlers or project content.
#[path = "../../tests/preview_layout.rs"]
mod layout;
use layout::Observations;
use serde_json::Value;
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{
    LogicalSize, PhysicalPosition, PhysicalSize, Webview, WebviewBuilder, WebviewUrl, Window,
    WindowBuilder, Wry,
    webview::{NewWindowResponse, PermissionResponse},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const COMMANDS: &[&str] = include!("../../app-commands.in");

fn main() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let root = profile.path().to_owned();
    let app = tauri::Builder::default()
        .invoke_handler(|invoke| {
            // The real manifest and ACL run first. Successful dispatch is inert.
            invoke.resolver.resolve("reached");
            true
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let window = WindowBuilder::new(app, "main")
                .title("Preview isolation trial")
                .inner_size(840., 560.)
                .visible(false)
                .build()?;
            thread::spawn(move || match trial(&window, &root) {
                Ok(result) => {
                    println!("Trial {result:?}, embed={}", result.embedded());
                    handle.exit(0);
                }
                Err(error) => {
                    eprintln!("Incomplete trial: {error}");
                    handle.exit(1);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!(
            "examples/preview_trial/tauri.conf.json"
        ))?;
    let code = app.run_return(|_, _| {});
    if code != 0 {
        return Err("preview trial did not finish".into());
    }
    Ok(())
}

fn builder(label: &str, url: WebviewUrl, root: &Path) -> WebviewBuilder<Wry> {
    let args = "--disable-background-networking --no-proxy-server --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE 127.0.0.1\"";
    WebviewBuilder::new(label, url)
        .additional_browser_args(args)
        .data_directory(root.join(label))
        .auto_resize()
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_permission_request(|_, _| PermissionResponse::Deny)
}

fn eval(view: &Webview, script: &str) -> Result<Value> {
    let (tx, rx) = mpsc::channel();
    view.eval_with_callback(script, move |data| {
        let _ = tx.send(data);
    })?;
    Ok(serde_json::from_str(
        &rx.recv_timeout(Duration::from_secs(5))?,
    )?)
}

fn until(view: &Webview, script: &str) -> Result<bool> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        if eval(view, script)? == true {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(40));
    }
    Ok(false)
}

fn focus(view: &Webview, other: &Webview) -> Result<bool> {
    view.set_focus()?;
    eval(view, "document.querySelector('input').focus()")?;
    let focused = until(
        view,
        "document.hasFocus() && document.activeElement.tagName === 'INPUT'",
    )?;
    Ok(focused && eval(other, "document.hasFocus()")? == false)
}

fn invoke(view: &Webview, commands: &[&str]) -> Result<Value> {
    let names = serde_json::to_string(commands)?;
    eval(
        view,
        &format!(
            r#"
        window.trial = null;
        Promise.all({names}.map(async name => {{
          try {{ return await window.__TAURI_INTERNALS__.invoke(name, {{}}); }}
          catch(error) {{ return /not allowed/i.test(String(error)) ? 'denied' : 'unknown'; }}
        }})).then(result => window.trial = result);
        true"#
        ),
    )?;
    if !until(view, "Array.isArray(window.trial)")? {
        return Err("IPC probe timed out".into());
    }
    eval(view, "window.trial")
}

#[cfg(windows)]
fn hit(window: &Window) -> Result<i64> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("hit.ps1"),
        ])
        .env("TRIAL_HWND", (window.hwnd()?.0 as isize).to_string())
        .env("TRIAL_OWNER", std::process::id().to_string())
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "hit test failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(std::str::from_utf8(&output.stdout)?.trim().parse()?)
}

#[cfg(not(windows))]
fn hit(_: &Window) -> Result<i64> {
    Err("WebView2 is required".into())
}

fn fixture() -> Result<tauri::Url> {
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/", server.local_addr()?).parse()?;
    server.set_nonblocking(true)?;
    thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            if let Ok((mut stream, _)) = server.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                if stream.read(&mut [0u8; 8192]).is_ok() {
                    let _=stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<!doctype html><title>Preview</title><input aria-label='Preview focus target'>");
                }
            } else {
                thread::sleep(Duration::from_millis(20));
            }
        }
    });
    Ok(url)
}

fn trial(window: &Window, root: &Path) -> Result<Observations> {
    let initial = window.inner_size()?;
    let main = window.add_child(
        builder("main", WebviewUrl::App("index.html".into()), root),
        PhysicalPosition::new(0, 0),
        initial,
    )?;
    if !until(&main, "!!document.querySelector('#menu')")? {
        return Err("main fixture unavailable".into());
    }
    let preview = window.add_child(
        builder("preview", WebviewUrl::External(fixture()?), root),
        PhysicalPosition::new((initial.width / 2) as i32, 0),
        PhysicalSize::new(initial.width / 2, initial.height),
    )?;
    if !until(
        &preview,
        "document.title === 'Preview' && !!document.querySelector('input')",
    )? {
        return Err("loopback fixture unavailable".into());
    }
    window.show()?;
    window.set_focus()?;
    let mut resize = true;
    for (width, height) in [(720., 480.), (900., 600.)] {
        window.set_size(LogicalSize::new(width, height))?;
        thread::sleep(Duration::from_millis(300));
        let client = window.inner_size()?;
        let pos = preview.position()?;
        let size = preview.size()?;
        println!("Client {client:?}, preview {pos:?} {size:?}");
        resize &= pos.x.abs_diff((client.width / 2) as i32) <= 2
            && pos.y == 0
            && size.width.abs_diff(client.width / 2) <= 2
            && size.height.abs_diff(client.height) <= 2;
    }
    let results = [
        focus(&main, &preview)?,
        focus(&preview, &main)?,
        focus(&main, &preview)?,
    ];
    println!("Focus main, child, main = {results:?}");
    let focus = results.into_iter().all(|ok| ok);
    if eval(
        &main,
        "document.elementFromPoint(innerWidth*.75,innerHeight*.25)?.id",
    )? != "menu"
    {
        return Err("main menu missing at overlap".into());
    }
    let menu_visible = hit(window)? == 1;
    println!("Main menu retained the native hit target: {menu_visible}");
    let control = invoke(&main, &["ui_ready"])?;
    if control != serde_json::json!(["reached"]) {
        return Err(format!("invalid positive control {control}").into());
    }
    let checked = invoke(&preview, COMMANDS)?;
    println!("Preview dispatch = {checked}");
    let list = checked.as_array().ok_or("no command results")?;
    if list.len() != COMMANDS.len() || list.iter().any(|r| r == "unknown") {
        return Err("incomplete command result".into());
    }
    let commands_denied = list.iter().all(|r| r == "denied");
    Ok(Observations {
        resize,
        menu_visible,
        focus,
        commands_denied,
    })
}
