//! A disposable, independent Edge page for the right pane. It has no Tauri
//! bindings, project context, existing user profile, or general protocol API.
//! The UI can send user input and receive an image and navigation metadata.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Request {
    Close {
        id: u32,
    },
    Frame {
        id: u32,
        width: u16,
        height: u16,
        scale: f64,
        events: Vec<Input>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Input {
    Navigate {
        url: String,
    },
    Back,
    Forward,
    Reload,
    Pointer {
        action: Pointer,
        x: f64,
        y: f64,
        pressed: bool,
        count: u16,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
        code: String,
        vk: u16,
        modifiers: u8,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pointer {
    Move,
    Down,
    Up,
}

#[derive(Serialize)]
pub struct Frame {
    url: String,
    title: String,
    back: bool,
    forward: bool,
    pixels: String,
}

#[derive(Clone, Default)]
pub struct State(Arc<Mutex<Option<Page>>>);

impl State {
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = None;
        }
    }

    pub fn handle(&self, request: Request) -> Result<Option<Frame>> {
        let mut guard = self.0.lock().map_err(|_| "failed")?;
        let Request::Frame {
            id,
            width,
            height,
            scale,
            events,
        } = request
        else {
            let Request::Close { id } = request else {
                return Err("failed");
            };
            if guard.as_ref().is_some_and(|page| page.id == id) {
                *guard = None;
            }
            return Ok(None);
        };
        if width == 0
            || height == 0
            || !(0.25..=3.0).contains(&scale)
            || f64::from(width.max(height)) * scale > 4097.0
            || events.len() > 64
        {
            return Err("failed");
        }
        if guard.as_ref().is_none_or(|p| p.id != id) {
            let Some(Input::Navigate { url }) = events.first() else {
                return Err("failed");
            };
            address(url)?;
            *guard = Some(Page::open(id)?);
        }
        let page = guard.as_mut().ok_or("failed")?;
        let result = page.frame((width, height, scale), events);
        if result.is_err() {
            *guard = None;
        }
        result.map(Some)
    }
}

fn address(value: &str) -> Result<String> {
    if value.len() > 8192 || value.chars().any(char::is_control) {
        return Err("failed");
    }
    let url = tauri::Url::parse(value).map_err(|_| "failed")?;
    if matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
    {
        Ok(url.into())
    } else {
        Err("failed")
    }
}

// Bind only to the child we started. No discovery of installed profiles,
// externally supplied ports, executables, page handles or protocol commands.
struct Instance {
    child: Child,
    profile: tempfile::TempDir,
}
impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Instance {
    fn start() -> Result<Self> {
        let exe = ["ProgramFiles(x86)", "ProgramFiles"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|parent| PathBuf::from(parent).join("Microsoft/Edge/Application/msedge.exe"))
            .find(|path| path.is_file())
            .ok_or("unavailable")?;
        let profile = tempfile::Builder::new()
            .prefix("ievolve-web-")
            .tempdir()
            .map_err(|_| "failed")?;
        let mut cmd = Command::new(exe);
        cmd.current_dir(profile.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .args([
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--disable-notifications",
                "--disable-extensions",
                "--disable-background-networking",
                "--disable-background-mode",
                "--remote-debugging-address=127.0.0.1",
                "--remote-debugging-port=0",
                "about:blank",
            ]);
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if name.starts_with("WEBVIEW2_")
                || name.starts_with("IEVOLVE_")
                || name.ends_with("_API_KEY")
                || name.ends_with("_TOKEN")
            {
                cmd.env_remove(key);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let child = cmd.spawn().map_err(|_| "unavailable")?;
        Ok(Self { child, profile })
    }

    fn connect(&mut self) -> Result<WebSocket<TcpStream>> {
        let endpoint = self.profile.path().join("DevToolsActivePort");
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if self.child.try_wait().map_err(|_| "failed")?.is_some() {
                break;
            }
            if let Ok(data) = fs::read_to_string(&endpoint) {
                let mut lines = data.lines();
                if let (Some(port), Some(path)) = (
                    lines.next().and_then(|p| p.parse::<u16>().ok()),
                    lines.next(),
                ) && path.starts_with("/devtools/browser/")
                {
                    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
                        .map_err(|_| "failed")?;
                    let timeout = Some(Duration::from_secs(8));
                    stream.set_nodelay(true).map_err(|_| "failed")?;
                    stream.set_read_timeout(timeout).map_err(|_| "failed")?;
                    stream.set_write_timeout(timeout).map_err(|_| "failed")?;
                    return tungstenite::client(format!("ws://{addr}{path}"), stream)
                        .map(|(socket, _)| socket)
                        .map_err(|_| "failed");
                }
            }
            thread::sleep(Duration::from_millis(35));
        }
        Err("unavailable")
    }
}

struct Page {
    id: u32,
    instance: Instance,
    socket: WebSocket<TcpStream>,
    seq: u64,
    session: String,
    size: Option<(u16, u16, f64)>,
}
impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.socket.send(Message::text(
            json!({"id":self.seq+1,"method":"Browser.close"}).to_string(),
        ));
        for _ in 0..30 {
            if !matches!(self.instance.child.try_wait(), Ok(None)) {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn field(value: &Value, key: &str) -> Result<String> {
    value[key].as_str().map(str::to_owned).ok_or("failed")
}

impl Page {
    fn open(id: u32) -> Result<Self> {
        let mut instance = Instance::start()?;
        let socket = instance.connect()?;
        let mut page = Self {
            id,
            instance,
            socket,
            seq: 0,
            session: String::new(),
            size: None,
        };
        page.call("Browser.setDownloadBehavior", json!({"behavior":"deny"}))?;
        page.call("Browser.grantPermissions", json!({"permissions":[]}))?;
        let targets = page.call("Target.getTargets", json!({}))?;
        let entry = targets["targetInfos"].as_array().and_then(|list| {
            list.iter()
                .find(|v| v["type"] == "page" && v["url"] == "about:blank")
        });
        let target = if let Some(entry) = entry {
            field(entry, "targetId")?
        } else {
            field(
                &page.call("Target.createTarget", json!({"url":"about:blank"}))?,
                "targetId",
            )?
        };
        page.session = field(
            &page.call(
                "Target.attachToTarget",
                json!({"targetId":target,"flatten":true}),
            )?,
            "sessionId",
        )?;
        page.call(
            "Page.setInterceptFileChooserDialog",
            json!({"enabled":true,"cancel":true}),
        )?;
        Ok(page)
    }

    fn call(&mut self, method: &'static str, params: Value) -> Result<Value> {
        // A compositor may drop a capture during a navigation. A late reply is
        // matched by sequence number and can never satisfy the next request.
        let timeout = if method == "Page.captureScreenshot" {
            2
        } else {
            8
        };
        self.socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(timeout)))
            .map_err(|_| "failed")?;
        self.seq += 1;
        let mut msg = json!({"id":self.seq,"method":method,"params":params});
        if !self.session.is_empty() {
            msg["sessionId"] = json!(self.session);
        }
        self.socket
            .send(Message::text(msg.to_string()))
            .map_err(|_| "failed")?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(9) {
            let Message::Text(raw) = self.socket.read().map_err(|_| method)? else {
                continue;
            };
            let mut reply: Value = serde_json::from_str(&raw).map_err(|_| "failed")?;
            if reply["id"] == self.seq {
                return reply.get_mut("result").map(Value::take).ok_or(method);
            }
        }
        Err("failed")
    }

    fn history(&mut self) -> Result<(usize, Vec<Value>)> {
        // A navigation can swap Edge's renderer after Page.navigate has
        // returned. Only retry the read, never replay clicks or form input.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            match self.call("Page.getNavigationHistory", json!({})) {
                Ok(mut data) => {
                    if let Some(index) = data["currentIndex"].as_u64().map(|i| i as usize)
                        && let Some(entries) = data["entries"].as_array_mut()
                        && entries
                            .get(index)
                            .and_then(|e| e["url"].as_str())
                            .is_some_and(|url| !url.is_empty() && url != "about:blank")
                    {
                        return Ok((index, std::mem::take(entries)));
                    }
                }
                Err("Page.getNavigationHistory") => {}
                Err(other) => return Err(other),
            }
            thread::sleep(Duration::from_millis(30));
        }
        Err("failed")
    }

    fn input(&mut self, event: Input) -> Result<()> {
        match event {
            Input::Navigate { url } => {
                let result = self.call("Page.navigate", json!({"url":address(&url)?}))?;
                if result.get("errorText").is_some() {
                    return Err("failed");
                }
            }
            Input::Back | Input::Forward => {
                let (index, entries) = self.history()?;
                let next = if matches!(event, Input::Back) {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                if let Some(entry) = entries.get(next)
                    && address(&field(entry, "url")?).is_ok()
                {
                    self.call(
                        "Page.navigateToHistoryEntry",
                        json!({"entryId":entry["id"]}),
                    )?;
                }
            }
            Input::Reload => {
                self.call("Page.reload", json!({}))?;
            }
            Input::Pointer {
                action,
                x,
                y,
                count,
                pressed,
            } => {
                let (kind, button, clicks) = match action {
                    Pointer::Move => ("mouseMoved", if pressed { "left" } else { "none" }, 0),
                    Pointer::Down => ("mousePressed", "left", count.clamp(1, 3)),
                    Pointer::Up => ("mouseReleased", "left", count.clamp(1, 3)),
                };
                self.call(
                    "Input.dispatchMouseEvent",
                    json!({"type":kind,"x":x,"y":y,
                    "button":button,"buttons":u8::from(pressed),"clickCount":clicks}),
                )?;
            }
            Input::Wheel { x, y, dx, dy } => {
                self.call(
                    "Input.dispatchMouseEvent",
                    json!({"type":"mouseWheel","x":x,"y":y,"deltaX":dx,"deltaY":dy}),
                )?;
            }
            Input::Type { text } => {
                if text.len() > 65536 {
                    return Err("failed");
                }
                self.call("Input.insertText", json!({"text":text}))?;
            }
            Input::Key {
                key,
                code,
                vk,
                modifiers,
            } => {
                if key.len() > 32 || code.len() > 32 || modifiers > 15 {
                    return Err("failed");
                }
                for kind in ["keyDown", "keyUp"] {
                    let mut params = json!({"type":kind,"key":key,"code":code,"windowsVirtualKeyCode":vk,"modifiers":modifiers});
                    if key == "Enter" && kind == "keyDown" {
                        params["text"] = json!("\r");
                    }
                    self.call("Input.dispatchKeyEvent", params)?;
                }
            }
        }
        Ok(())
    }
    fn frame(&mut self, size: (u16, u16, f64), events: Vec<Input>) -> Result<Frame> {
        if self.size != Some(size) {
            self.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width":size.0,"height":size.1,
                "deviceScaleFactor":size.2,"mobile":false}),
            )?;
            self.size = Some(size);
        }
        let commit = events.iter().any(|event| match event {
            Input::Pointer {
                action: Pointer::Up,
                ..
            }
            | Input::Reload
            | Input::Back
            | Input::Forward => true,
            Input::Key { key, .. } => key == "Enter",
            _ => false,
        });
        for event in events {
            self.input(event).map_err(|_| "input")?;
        }
        if commit {
            // Allow the old renderer to hand off a form/link transition before
            // asking the compositor for an image of the new document.
            thread::sleep(Duration::from_millis(45));
        }
        // A link or a form can commit a cross-document navigation while a
        // frame is being rasterized. Discard that frame and re-read history.
        for _ in 0..4 {
            match self.capture() {
                Err("Page.captureScreenshot") => thread::sleep(Duration::from_millis(45)),
                response => return response,
            }
        }
        Err("capture")
    }

    fn capture(&mut self) -> Result<Frame> {
        let (index, entries) = self.history().map_err(|_| "history")?;
        let item = entries.get(index).ok_or("history")?;
        let url = address(&field(item, "url")?).map_err(|_| "address")?;
        let title = item["title"].as_str().unwrap_or_default().to_owned();
        let back = index > 0 && entries[index - 1]["url"] != "about:blank";
        let forward = entries.len() > index + 1;
        let mut image = self.call(
            "Page.captureScreenshot",
            json!({"format":"jpeg","quality":93,"optimizeForSpeed":true}),
        )?;
        let Value::String(pixels) = image["data"].take() else {
            return Err("failed");
        };
        Ok(Frame {
            url,
            title,
            back,
            forward,
            pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_web_addresses_without_credentials() {
        for bad in [
            "file:///C:/secret",
            "javascript:alert(0)",
            "data:text/html,abc",
            "https://a:b@example.org",
            "edge://settings",
            "ws://localhost/",
        ] {
            assert!(address(bad).is_err());
        }
        assert_eq!(
            address("http://127.0.0.1:5173"),
            Ok("http://127.0.0.1:5173/".into())
        );
        assert!(address("https://example.org").is_ok());
    }
    #[test]
    #[ignore = "requires Microsoft Edge on Windows"]
    fn private_edge_profile() -> std::result::Result<(), Box<dyn std::error::Error>> {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let url = format!("http://{}/", server.local_addr()?);
        thread::spawn(move || {
            for mut sock in server.incoming().take(6).flatten() {
                let mut buf = [0; 4096];
                let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
                let _ = sock.read(&mut buf);
                let _=sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<title>Preview</title><form><button style='width:100px;height:50px' name='test' value='ok'>Go</button></form>");
            }
        });
        let mut page = Page::open(1)?;
        let path = page.instance.profile.path().to_owned();
        let frame = page.frame((800, 600, 1.5), vec![Input::Navigate { url: url.clone() }])?;
        assert_eq!(frame.url, url);
        assert!(!frame.pixels.is_empty());
        let click = |action, pressed| Input::Pointer {
            x: 30.0,
            y: 20.0,
            action,
            pressed,
            count: 1,
        };
        page.frame(
            (800, 600, 1.5),
            vec![click(Pointer::Down, true), click(Pointer::Up, false)],
        )?;
        thread::sleep(Duration::from_millis(100));
        let next = page.frame((800, 600, 1.5), vec![])?;
        assert_eq!(next.url, format!("{url}?test=ok"));
        assert!(next.back);
        drop(page);
        assert!(!path.exists());
        Ok(())
    }
    #[test]
    fn no_connection_before_navigation() {
        let state = State::default();
        assert!(
            state
                .handle(Request::Frame {
                    id: 1,
                    width: 800,
                    height: 600,
                    scale: 1.5,
                    events: vec![Input::Back]
                })
                .is_err()
        );
        assert!(
            serde_json::from_value::<Input>(
                json!({"kind":"navigate","url":"https://example.org","method":"script"})
            )
            .is_err()
        );
    }
}
