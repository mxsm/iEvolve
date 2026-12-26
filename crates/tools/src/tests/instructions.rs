use super::*;

#[test]
fn loads_only_ancestors_in_order_and_keeps_exact_utf8() -> Result {
    let temp = tempfile::tempdir()?;
    // A Windows temporary folder can use a short name such as RUNNER~1, while
    // the project root is always resolved. Compare paths in the same spelling.
    let root = temp.path().canonicalize()?;
    let text = root.to_str().ok_or("temporary path")?;
    let project = Path::new(text.strip_prefix(r"\\?\").unwrap_or(text)).join("project");
    let current = project.join("src/组件/deep");
    fs::create_dir_all(current.join("child"))?;
    fs::write(temp.path().join("AGENTS.md"), "outside")?;
    fs::write(project.join("AGENTS.md"), "\u{feff}root\r\n")?;
    fs::write(project.join("CLAUDE.md"), [0xff])?;
    fs::write(project.join("src/CLAUDE.md"), "fallback\n")?;
    fs::write(current.join("AGENTS.md"), "保持原文")?;
    fs::write(current.join("CLAUDE.md"), "lower precedence")?;
    fs::write(current.join("child/AGENTS.md"), "descendant")?;
    let expected = vec![
        ("AGENTS.md".to_string(), "\u{feff}root\r\n".to_string()),
        ("src/CLAUDE.md".to_string(), "fallback\n".to_string()),
        (
            "src/组件/deep/AGENTS.md".to_string(),
            "保持原文".to_string(),
        ),
    ];
    assert_eq!(instructions(&project, &current)?, expected);
    assert_eq!(
        instructions(&project, Path::new("src/组件/deep"))?,
        expected
    );
    assert_eq!(instructions(&project, &project)?, expected[..1]);
    assert_eq!(instructions(&project, Path::new("."))?, expected[..1]);
    #[cfg(windows)]
    {
        assert_eq!(instructions(&project.canonicalize()?, &current)?, expected);
        assert_eq!(instructions(&project, &current.canonicalize()?)?, expected);
    }
    Ok(())
}

#[test]
fn absence_differs_from_empty_or_blocked_preferred_instructions() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    assert!(instructions(root, root)?.is_empty());
    fs::write(root.join("CLAUDE.md"), "fallback")?;
    let preferred = root.join("AGENTS.md");
    fs::write(&preferred, "")?;
    assert_eq!(
        instructions(root, root)?,
        [("AGENTS.md".into(), String::new())]
    );
    for bytes in [
        vec![0xff],
        b"a\0b".to_vec(),
        b"-----BEGIN TEST PRIVATE KEY-----".to_vec(),
        vec![b'x'; scan::MAX_FILE + 1],
    ] {
        fs::write(&preferred, bytes)?;
        assert!(instructions(root, root).is_err());
    }
    fs::remove_file(&preferred)?;
    fs::create_dir(&preferred)?;
    assert!(instructions(root, root).is_err());
    Ok(())
}

#[test]
fn ignored_or_linked_instructions_never_enable_the_fallback() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let current = project.join("src");
    fs::create_dir_all(&current)?;
    fs::write(project.join("AGENTS.md"), "top-level")?;
    fs::write(current.join("CLAUDE.md"), "fallback")?;
    let file = current.join("AGENTS.md");
    fs::write(&file, "hidden")?;
    fs::write(current.join(".gitignore"), "AGENTS.md\n")?;
    assert!(instructions(&project, &current).is_err());
    fs::remove_file(current.join(".gitignore"))?;
    fs::remove_file(&file)?;
    let outside = temp.path().join("outside");
    fs::write(&outside, "unavailable")?;
    fs::hard_link(&outside, &file)?;
    assert!(instructions(&project, &current).is_err());
    fs::remove_file(&file)?;
    symlink_file(&outside, &file)?;
    assert!(instructions(&project, &current).is_err());
    fs::remove_file(&file)?;
    symlink_file(temp.path().join("missing"), &file)?;
    assert!(instructions(&project, &current).is_err());
    Ok(())
}

#[test]
fn rejects_escape_links_private_paths_and_missing_directories() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    let outside = temp.path().join("project-other");
    fs::create_dir_all(root.join(".ssh"))?;
    fs::create_dir_all(root.join("ignored"))?;
    fs::create_dir_all(root.join("actual"))?;
    fs::create_dir(&outside)?;
    fs::write(root.join("AGENTS.md"), "root")?;
    fs::write(root.join(".gitignore"), "ignored/\n")?;
    symlink_dir(&outside, root.join("outside"))?;
    symlink_dir(root.join("actual"), root.join("inside"))?;
    for current in [
        outside,
        root.join("outside"),
        root.join("inside"),
        root.join("missing"),
        root.join(".ssh"),
        root.join("ignored"),
        root.join("AGENTS.md"),
        root.join("actual/../actual"),
        "../project-other".into(),
    ] {
        assert!(instructions(&root, &current).is_err(), "{current:?}");
    }
    Ok(())
}

#[test]
fn total_bytes_are_bounded_across_all_levels() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let current = root.join("src");
    fs::create_dir(&current)?;
    fs::write(root.join("AGENTS.md"), vec![b'a'; scan::MAX_FILE])?;
    fs::write(current.join("CLAUDE.md"), "x")?;
    assert!(instructions(root, &current).is_err());
    Ok(())
}
