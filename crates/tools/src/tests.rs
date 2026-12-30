use super::*;
use futures_executor::block_on;
use ievolve_core::{Effect, RetrySafety, ToolCall, ToolOutput};
use serde_json::{Value, json, value::to_raw_value};
use std::fs;

mod discussion;
mod editing;
mod instructions;
mod range;
mod scoped;
mod staging;
mod symbols;
mod terminal;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn call(name: &str, arguments: Value) -> Result<ToolCall> {
    Ok(ToolCall {
        call_id: "test".into(),
        name: name.into(),
        arguments: to_raw_value(&arguments)?,
    })
}

fn read(tools: &[Arc<dyn Tool>], path: &str) -> Result<ToolOutput> {
    Ok(block_on(
        tools[0].run(&call("read", json!({"path":path}))?),
    )?)
}

fn search(tools: &[Arc<dyn Tool>], query: &str) -> Result<ToolOutput> {
    Ok(block_on(
        tools[1].run(&call("search", json!({"query":query}))?),
    )?)
}

#[test]
fn strict_specs_and_effects_match_the_calls() -> Result {
    let tmp = tempfile::tempdir()?;
    let tools = read_only(tmp.path())?;
    assert_eq!(tools.len(), 4);
    for (index, name, key, value, scope) in [
        (0, "read", "path", "src/main.rs", "src/main.rs"),
        (1, "search", "query", "fn main", "."),
    ] {
        let spec = tools[index].spec();
        assert_eq!(spec.name, name);
        assert_eq!(spec.retry, RetrySafety::Repeatable);
        let schema: Value = serde_json::from_str(spec.parameters.get())?;
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"][key]["type"], "string");
        assert_eq!(schema["required"], json!([key]));
        let valid = call(name, json!({(key):value}))?;
        assert_eq!(tools[index].effects(&valid)?, [Effect::Read(scope.into())]);
        for invalid in [
            call("write", json!({(key):value}))?,
            call(name, json!({(key):value, "extra":true}))?,
            call(name, json!({(key):""}))?,
            call(name, json!([value]))?,
            call(name, json!({(key):"x".repeat(8192)}))?,
        ] {
            assert!(tools[index].effects(&invalid).is_err());
            assert!(block_on(tools[index].run(&invalid)).is_err());
        }
    }
    Ok(())
}

#[test]
fn numbered_utf8_lines_and_stable_literal_search() -> Result {
    let tmp = tempfile::tempdir()?;
    fs::create_dir(tmp.path().join("src"))?;
    fs::write(tmp.path().join("src/文档"), "abc\r\nxyz\r\nx.*z\r\n")?;
    fs::write(tmp.path().join("a"), "x.*z")?;
    let tools = read_only(tmp.path())?;
    let text = read(&tools, "src/文档")?;
    assert!(text.ok);
    assert_eq!(text.output, "1: abc\n2: xyz\n3: x.*z\n");
    let hits = search(&tools, "x.*z")?;
    assert!(hits.ok);
    assert_eq!(hits.output, "a:1: x.*z\nsrc/文档:3: x.*z\n");
    assert_eq!(hits, search(&tools, "x.*z")?);
    assert!(search(&tools, "absent")?.ok);
    Ok(())
}

#[test]
fn both_tools_apply_fresh_nested_rules_without_git() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for dir in ["src", "private", "nested/.git"] {
        fs::create_dir_all(root.join(dir))?;
    }
    fs::write(
        root.join(".gitignore"),
        "\u{feff}*.log\r\nprivate/\n!private/keep\n",
    )?;
    fs::write(root.join("src/.gitignore"), "!keep.log\n/local\n")?;
    fs::write(root.join("private/.gitignore"), [0xff])?;
    let forbidden = [
        "cache.log",
        "src/cache.log",
        "src/local",
        "private/keep",
        "nested/.git/config",
        ".ENV",
        "src/.env.local",
    ];
    for file in forbidden {
        fs::write(root.join(file), "marker secret")?;
    }
    fs::write(root.join("src/keep.log"), "marker public")?;
    let tools = read_only(root)?;
    for name in forbidden {
        assert!(!read(&tools, name).is_ok_and(|r| r.ok), "{name}");
    }
    assert_eq!(
        search(&tools, "marker")?.output,
        "src/keep.log:1: marker public\n"
    );
    assert!(read(&tools, "src/keep.log")?.ok);
    fs::write(root.join("src/.gitignore"), "*\n")?;
    assert!(!read(&tools, "src/keep.log")?.ok);
    assert!(!search(&tools, "marker")?.output.contains("marker"));
    Ok(())
}

#[test]
fn reject_traversal_and_ambiguous_components_before_dispatch() -> Result {
    let tmp = tempfile::tempdir()?;
    let tools = read_only(tmp.path())?;
    for path in [
        "../outside",
        "folder/../x",
        r"folder\..\x",
        r"\\server\share\file",
        "/outside",
        r"C:\outside",
        "C:outside",
        "file:ads",
        "file ",
        "file.",
        ".git/HEAD",
        "dir/.GiT/config",
        "GIT~1/config",
        "folder//file",
        "COM¹.txt",
        "AUX",
        "file\0",
    ] {
        let request = call("read", json!({"path":path}))?;
        assert!(tools[0].effects(&request).is_err(), "{path:?}");
        assert!(block_on(tools[0].run(&request)).is_err(), "{path:?}");
    }
    Ok(())
}

#[cfg(unix)]
use std::os::unix::fs::{symlink as symlink_dir, symlink as symlink_file};
#[cfg(windows)]
use std::os::windows::fs::{symlink_dir, symlink_file};

#[test]
fn links_and_replaced_directories_cannot_bypass_checks() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(project.join("src"))?;
    fs::create_dir(&outside)?;
    fs::write(outside.join("file"), "marker secret")?;
    fs::write(project.join("good"), "marker public")?;
    fs::hard_link(outside.join("file"), project.join("hard"))?;
    symlink_file(outside.join("file"), project.join("link"))?;
    let tools = read_only(&project)?;
    let request = call("read", json!({"path":"src/file"}))?;
    tools[0].effects(&request)?;
    fs::remove_dir(project.join("src"))?;
    symlink_dir(&outside, project.join("src"))?;
    assert!(!block_on(tools[0].run(&request))?.ok);
    for name in ["hard", "link", "src/file"] {
        assert!(!read(&tools, name)?.ok);
    }
    assert_eq!(search(&tools, "marker")?.output, "good:1: marker public\n");
    assert!(read_only(&project.join("src")).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn junctions_are_never_searched() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    fs::create_dir(tmp.path().join("outside"))?;
    fs::write(tmp.path().join("outside/file"), "marker")?;
    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", "project\\alias", "outside"])
        .current_dir(tmp.path())
        .output()?;
    assert!(status.status.success());
    assert!(project.join("alias/file").is_file());
    let tools = read_only(&project)?;
    assert!(!read(&tools, "alias/file")?.ok);
    assert!(!search(&tools, "marker")?.output.contains("marker"));
    assert!(Project::open(&project)?.files(|_| true)?.is_empty());
    Ok(())
}

#[test]
fn replacing_the_project_root_invalidates_both_tools() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("file"), "marker original")?;
    let tools = read_only(&project)?;
    fs::rename(&project, tmp.path().join("moved"))?;
    fs::create_dir(&project)?;
    fs::write(project.join("file"), "marker replacement")?;
    assert!(!read(&tools, "file")?.ok);
    assert!(!search(&tools, "marker")?.ok);
    Ok(())
}

#[test]
fn unsafe_or_malformed_ignore_rules_deny_access() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    let outside = tmp.path().join("outside");
    let rules = project.join(".gitignore");
    fs::write(&outside, "# no patterns\n")?;
    fs::write(project.join("file"), "marker")?;
    let tools = read_only(&project)?;
    for bad in 0..4 {
        match bad {
            0 => symlink_file(&outside, &rules)?,
            1 => fs::hard_link(&outside, &rules)?,
            2 => fs::write(&rules, [0xff])?,
            _ => fs::write(&rules, "x".repeat(1_048_577))?,
        }
        assert!(!read(&tools, "file")?.ok);
        assert!(!search(&tools, "marker")?.ok);
        fs::remove_file(&rules)?;
    }
    Ok(())
}

#[test]
fn the_runtime_thread_does_not_do_blocking_file_io() -> Result {
    use std::{future::poll_fn, sync::mpsc, task::Poll, time::Duration};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()?;
    let tmp = tempfile::tempdir()?;
    fs::write(tmp.path().join("file"), "text")?;
    let tools = read_only(tmp.path())?;
    let request = call("read", json!({"path":"file"}))?;
    let (release, block) = mpsc::channel();
    let (ready, wait) = mpsc::channel();
    let blocker = runtime.spawn_blocking(move || {
        let _ = ready.send(());
        let _ = block.recv_timeout(Duration::from_secs(10));
    });
    wait.recv_timeout(Duration::from_secs(5))?;
    runtime.block_on(async {
        let mut read = tools[0].run(&request);
        let pending = poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx).is_pending())).await;
        release.send(())?;
        blocker.await?;
        assert!(pending);
        assert!(read.await?.ok);
        Ok(())
    })
}

#[test]
fn binary_files_are_excluded_and_long_lines_are_bounded_at_utf8_boundaries() -> Result {
    let tmp = tempfile::tempdir()?;
    let tools = read_only(tmp.path())?;
    fs::write(tmp.path().join("binary"), "marker\0secret")?;
    fs::write(tmp.path().join("invalid"), [0xff])?;
    fs::write(
        tmp.path().join("large"),
        format!("marker{}", "文".repeat(MAX_OUTPUT)),
    )?;
    for name in ["binary", "invalid"] {
        assert!(!read(&tools, name)?.ok);
    }
    for result in [read(&tools, "large")?, search(&tools, "marker")?] {
        assert!(result.ok);
        assert!(result.output.len() <= MAX_OUTPUT);
        assert!(result.output.contains("truncated"));
        assert!(!result.output.contains("secret"));
    }
    Ok(())
}
pub(super) fn image_read(
    root: &std::path::Path,
    path: &str,
    images: bool,
) -> std::result::Result<ToolOutput, RunError> {
    let tools = readers(root, None, images)?;
    let call = call("read", json!({"path":path})).map_err(|_| invalid())?;
    block_on(tools[0].run(&call))
}
