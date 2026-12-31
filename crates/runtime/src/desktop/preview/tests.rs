use super::*;
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Instant,
};
type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn hostile_content_has_no_live_resources_attributes_form_values_or_instructions() -> Test {
    let html = r#"<script>network()</script><img src="http://127.0.0.1:80/bad" onload="call()"><style>body{}</style>
        <button onclick="call()">Cart <strong>quantity</strong></button><iframe>private</iframe><input value="secret">
        <svg onload="call()"><text>not shown</text></svg><textarea>private</textarea><a href="/unsafe">/undo 4</a>"#;
    let p = LocalPage::parse("example", Some(8080), html, &"".into())?;
    let json = serde_json::to_string(&p.nodes)?;
    for excluded in [
        "network",
        "127.0.",
        "call()",
        "private",
        "secret",
        "not shown",
        "unsafe",
        "body{}",
    ] {
        assert!(!json.contains(excluded), "{excluded}");
    }
    let index = p
        .nodes
        .iter()
        .position(|n| n.tag == "button")
        .ok_or("button")?;
    let element = p.selected("example", index)?.ok_or("selection")?;
    assert_eq!(element.text, "Cart quantity");
    assert!(p.selected("other", index).is_err());
    assert!(p.selected("example", usize::MAX)?.is_none());
    let slash = p.nodes.iter().position(|n| n.tag == "a").ok_or("link")?;
    let picked = p.selected("example", slash)?.ok_or("link")?;
    let input = p.quote(&picked, "Explain the link")?;
    assert!(input.pasted && input.text.contains("untrusted") && !input.text.starts_with('/'));
    assert!(input.text.contains(r#""port":8080"#));
    let project = LocalPage::parse("example", None, html, &"".into())?;
    let selected = project.selected("example", slash)?.ok_or("link")?;
    let comment = project.quote(&selected, "Explain the link")?;
    assert!(comment.text.contains(r#""source":"index.html""#));
    assert!(!comment.text.contains(r#""port""#));
    assert!(
        LocalPage::parse("example", Some(8080), "<script>only()</script>", &"".into()).is_err()
    );
    Ok(())
}

#[test]
fn the_selected_port_cannot_redirect_to_another_listener() -> Test {
    let sink = TcpListener::bind(("127.0.0.1", 0))?;
    sink.set_nonblocking(true)?;
    let url = sink.local_addr()?;
    let selected = TcpListener::bind(("127.0.0.1", 0))?;
    let port = selected.local_addr()?.port();
    let task = thread::spawn(move || -> std::io::Result<()> {
        let (mut client, _) = selected.accept()?;
        let mut buffer = [0; 4096];
        let n = client.read(&mut buffer)?;
        let request = String::from_utf8_lossy(&buffer[..n]).to_ascii_lowercase();
        assert!(request.starts_with("get / http/1.1"));
        assert!(!request.contains("cookie:") && !request.contains("authorization:"));
        write!(
            client,
            "HTTP/1.1 302 Found\r\nLocation: http://{url}/\r\nContent-Length: 0\r\n\r\n"
        )
    });
    assert!(local_html(port).is_err());
    task.join().map_err(|_| "server")??;
    assert_eq!(
        sink.accept().err().map(|e| e.kind()),
        Some(std::io::ErrorKind::WouldBlock)
    );
    Ok(())
}

#[test]
fn unregistered_projects_and_unauthorized_sessions_cannot_forward() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::test_client(tmp.path());
    let project = tmp.path().join("example");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    let d = Desktop::new(access);
    assert!(d.open_preview("unknown", 4000, None).is_err());
    assert!(d.open_preview(&key, 0, None).is_err());
    assert!(d.open_preview(&key, 4000, Some("other")).is_err());
    assert!(d.knowledge_review(&key)?.data.is_none());
    Ok(())
}

#[test]
fn static_preview_needs_no_server_or_process() -> Test {
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("index.html"), "<h1>Local preview</h1>")?;
    let text = index_html(temp.path(), &"".into())?;
    assert_eq!(text, "<h1>Local preview</h1>");
    Ok(())
}

#[test]
fn declining_preview_never_connects_to_the_selected_service() -> Test {
    let tmp = tempfile::tempdir()?;
    let access = super::super::test_client(tmp.path());
    let project = tmp.path().join("example");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    let inbox = super::super::Prompts::default();
    let viewer = Desktop::new(access).with_prompts(inbox.clone());
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let task = thread::spawn(move || viewer.open_preview(&key, port, None));
    let start = Instant::now();
    let prompt = loop {
        if let Some(p) = inbox.approval() {
            break p;
        }
        if task.is_finished() || start.elapsed().as_secs() > 5 {
            return Err("no prompt".into());
        }
        thread::sleep(Duration::from_millis(15));
    };
    assert!(
        prompt
            .facts
            .iter()
            .any(|f| f.value.contains(&format!("127.0.0.1:{port}")))
    );
    assert!(matches!(
        inbox.approve(&prompt.session, &prompt.id, &prompt.digest, false),
        ActionResult::Done { .. }
    ));
    assert!(matches!(task.join().map_err(|_|"thread")?,Err(e) if e.code=="approval_declined"));
    assert_eq!(
        listener.accept().err().map(|e| e.kind()),
        Some(std::io::ErrorKind::WouldBlock)
    );
    Ok(())
}
