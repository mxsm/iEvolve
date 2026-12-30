use super::*;

pub(super) fn page(
    tools: &[Arc<dyn Tool>],
    path: &str,
    start: usize,
    max: usize,
    revision: Value,
) -> Result<ToolOutput> {
    let args = json!({"path":path, "start_line":start, "max_lines":max, "revision":revision});
    let tool = tools
        .iter()
        .find(|t| t.spec().name == "read_range")
        .ok_or("page tool")?;
    let call = call("read_range", args)?;
    assert_eq!(tool.effects(&call)?, [Effect::Read(path.into())]);
    Ok(block_on(tool.run(&call))?)
}

fn reconstruct(tools: &[Arc<dyn Tool>], path: &str, text: &str) -> Result<usize> {
    let mut numbered = String::new();
    let mut revision = Value::Null;
    let mut start = 1;
    let mut pages = 0;
    loop {
        let result = page(tools, path, start, 1000, revision.clone())?;
        assert!(
            result.ok && result.output.len() <= MAX_OUTPUT,
            "{path} page {start}"
        );
        let (meta, body) = result.output.split_once('\n').ok_or("missing metadata")?;
        let meta: Value = serde_json::from_str(meta)?;
        if pages != 0 {
            assert_eq!(meta["revision"], revision);
        }
        revision = meta["revision"].clone();
        assert_eq!(revision.as_str().ok_or("revision")?.len(), 64);
        pages += 1;
        numbered.push_str(body);
        if text.is_empty() {
            assert!(meta["start_line"].is_null() && meta["end_line"].is_null());
        } else {
            assert_eq!(meta["start_line"], start);
            assert_eq!(meta["end_line"], start + body.lines().count() - 1);
        }
        if meta["eof"] == true {
            assert!(meta["next_line"].is_null());
            break;
        }
        let next = usize::try_from(meta["next_line"].as_u64().ok_or("next")?)?;
        assert!(next > start);
        start = next;
    }
    let expected = text
        .lines()
        .enumerate()
        .map(|(i, line)| format!("{}: {line}\n", i + 1))
        .collect::<String>();
    assert_eq!(numbered, expected, "{path}");
    Ok(pages)
}

#[test]
fn pages_keep_complete_lines_and_reject_invalid_or_stale_reads() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let tools = read_only(root)?;
    let path = root.join("code");
    fs::write(&path, "")?;
    assert_eq!(reconstruct(&tools, "code", "")?, 1);
    let text = format!("一\r\n{}last", "文\r\n\n".repeat(600));
    fs::write(&path, &text)?;
    assert!(reconstruct(&tools, "code", &text)? > 1);
    let first = page(&tools, "code", 1, 1, Value::Null)?;
    let (meta, body) = first.output.split_once('\n').ok_or("metadata")?;
    assert_eq!(body, "1: 一\n");
    let meta: Value = serde_json::from_str(meta)?;
    assert_eq!(meta["next_line"], 2);
    fs::write(&path, "changed\nsecond")?;
    let stale = page(&tools, "code", 2, 1, meta["revision"].clone())?;
    assert!(
        !stale.ok && stale.output.contains("revision changed") && !stale.output.contains("second")
    );
    assert!(!page(&tools, "code", 3, 1, Value::Null)?.ok);
    fs::write(&path, "文".repeat(4096))?;
    let long = page(&tools, "code", 1, 1, Value::Null)?;
    assert!(!long.ok && long.output.contains("too long") && !long.output.contains('文'));
    fs::write(root.join(".gitignore"), "code\n")?;
    assert!(!page(&tools, "code", 1, 2, Value::Null)?.ok);
    for (name, start, max) in [
        ("code", 0, 3),
        ("code", 1, 0),
        ("code", 1, 1001),
        ("../code", 1, 1),
        (".env", 1, 1),
        ("file.png", 1, 1),
    ] {
        assert!(page(&tools, name, start, max, Value::Null).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "set IEVOLVE_RANGE_CORPUS to a checkout containing crates/"]
fn reconstruct_reference_sources() -> Result {
    let root =
        std::path::PathBuf::from(std::env::var_os("IEVOLVE_RANGE_CORPUS").ok_or("checkout")?)
            .join("crates");
    let tools = read_only(&root)?;
    let mut files = 0;
    let mut pages = 0;
    let mut truncated = 0;
    for name in project_files(&root)?
        .into_iter()
        .filter(|p| p.ends_with(".rs"))
    {
        let text = fs::read_to_string(root.join(&name))?;
        truncated += usize::from(read(&tools, &name)?.output.ends_with("[truncated]\n"));
        pages += reconstruct(&tools, &name, &text)?;
        files += 1;
    }
    assert!(files > 0);
    eprintln!(
        "Reconstructed {files} files from {pages} pages. {truncated} legacy reads truncated."
    );
    Ok(())
}
