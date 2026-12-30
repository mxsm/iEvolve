use super::*;

fn args(cursor: Value) -> Value {
    json!({"query":"命中","directory":"src","extension":"rs","context":1,"cursor":cursor})
}

pub(super) fn page(tools: &[Arc<dyn Tool>], args: Value) -> Result<(Value, String)> {
    let tool = tools
        .iter()
        .find(|t| t.spec().name == "search_scope")
        .ok_or("search")?;
    let call = call("search_scope", args)?;
    let output = block_on(tool.run(&call))?;
    if !output.ok {
        return Err(output.output.into());
    }
    assert!(output.output.len() <= MAX_OUTPUT);
    let (meta, body) = output.output.split_once('\n').ok_or("metadata")?;
    Ok((serde_json::from_str(meta)?, body.into()))
}

#[test]
fn pages_have_distinct_numbered_hits_and_a_query_bound_cursor() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir_all(root.join("src/inner"))?;
    fs::create_dir_all(root.join("outside"))?;
    fs::write(root.join(".gitignore"), "src/hidden.rs\n")?;
    fs::write(root.join("src/inner/.gitignore"), "private.rs\n")?;
    for file in [
        "src/hidden.rs",
        "src/inner/private.rs",
        "outside/a.rs",
        "src/a.js",
    ] {
        fs::write(root.join(file), "命中 excluded")?;
    }
    fs::write(
        root.join("src/a.rs"),
        "before\r\n命中\r\nafter\r\n".repeat(100),
    )?;
    fs::write(root.join("src/inner/b.rs"), "命中")?;
    let tools = read_tracked(
        root,
        Arc::new(|_| panic!("search cannot authorize editing")),
    )?;
    let tool = tools
        .iter()
        .find(|t| t.spec().name == "search_scope")
        .ok_or("tool")?;
    assert_eq!(
        tool.effects(&call("search_scope", args(Value::Null))?)?,
        [Effect::Read("src".into())]
    );
    let mut cursor = Value::Null;
    let mut hits = Vec::new();
    for _ in 0..10 {
        let (header, body) = page(&tools, args(cursor.clone()))?;
        assert!(header["scan_limit"].is_null());
        assert!(!body.contains("excluded"));
        let matches: Vec<_> = body
            .lines()
            .filter(|s| s.ends_with(": 命中"))
            .map(str::to_owned)
            .collect();
        assert_eq!(matches.len(), header["matches"]);
        hits.extend(matches);
        if cursor.is_null() {
            assert!(body.contains("src/a.rs:1- before\nsrc/a.rs:2: 命中\nsrc/a.rs:3- after"));
            for (key, value) in [
                ("directory", json!("outside")),
                ("query", json!("else")),
                ("extension", json!("js")),
                ("context", json!(2)),
            ] {
                let mut changed = args(header["next_cursor"].clone());
                changed[key] = value;
                assert!(page(&tools, changed).is_err());
            }
        }
        cursor = header["next_cursor"].clone();
        if cursor.is_null() {
            assert_eq!(header["status"], "complete");
            break;
        }
        assert_eq!(header["status"], "page_limit");
    }
    assert!(cursor.is_null());
    let mut expected: Vec<_> = (0..100)
        .map(|i| format!("src/a.rs:{}: 命中", i * 3 + 2))
        .collect();
    expected.push("src/inner/b.rs:1: 命中".into());
    assert_eq!(hits, expected);
    Ok(())
}

#[test]
fn distinguish_no_hits_from_scan_limits_and_refuse_bad_scopes() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/no.rs"), "nothing")?;
    let tools = read_only(root)?;
    assert_eq!(page(&tools, args(Value::Null))?.0["status"], "no_matches");
    for (key, value) in [
        ("directory", json!("../src")),
        ("directory", json!("src/no.rs")),
        ("directory", json!("missing")),
        ("extension", json!("*.rs")),
        ("context", json!(4)),
        ("cursor", json!("1-bad")),
    ] {
        let mut bad = args(Value::Null);
        bad[key] = value;
        assert!(page(&tools, bad).is_err());
    }
    fs::write(root.join("src/no.rs"), "x".repeat(1024 * 1024 + 1))?;
    let (head, body) = page(&tools, args(Value::Null))?;
    assert_eq!(head["status"], "incomplete");
    assert_eq!(head["scan_limit"], "file_bytes");
    assert!(body.is_empty());
    fs::write(
        root.join("src/no.rs"),
        format!("命中{}\n命中", "文".repeat(3000)),
    )?;
    let (head, body) = page(&tools, args(Value::Null))?;
    assert_eq!(head["matches"], 2);
    assert!(body.contains("[matching line too long]") && body.contains("2: 命中"));
    Ok(())
}
