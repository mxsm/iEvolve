mod crash;

use super::*;
use crate::POLL;
use std::thread;

const TIMEOUT: Duration = Duration::from_secs(12);

fn sample() -> Files {
    vec![("src/a".into(), "hello\r\nthere".into())]
}

#[test]
fn the_full_temporary_root_is_protected_even_when_the_environment_uses_a_short_name()
-> io::Result<()> {
    let raw = env::temp_dir();
    let long = winsafe::GetLongPathName(&text(&raw)?).map_err(|_| unavailable())?;
    let directory = Path::new(&long);
    let tool = tempfile::tempdir_in(directory)?;
    assert!(staging::tool(&text(tool.path())?).is_ok());
    assert!(staging::tool(long.trim_end_matches(['\\', '/'])).is_err());
    let alias = raw.join(tool.path().file_name().ok_or_else(unavailable)?);
    if text(&alias)?.contains('~') {
        assert!(staging::tool(&text(&alias)?).is_err());
    }
    Ok(())
}

#[test]
fn malformed_names_and_ambient_permissions_are_rejected() -> io::Result<()> {
    for name in [
        r"\\server\tools",
        r"C:\",
        r"C:\Windows",
        r"C:\.\Windows",
        r"C:\Windows\System32;other",
        r"C:\Windows\System32:stream",
        r"C:\Users\USER~1",
    ] {
        assert!(staging::tool(name).is_err(), "{name}");
    }
    for name in [
        ".git/config",
        "NUL",
        "a:stream",
        "../file",
        ".env",
        "t/COM¹",
    ] {
        assert!(Stage::new(&vec![(name.into(), "".into())], &|| false).is_err());
    }
    let stage = Stage::new(&sample(), &|| false)?;
    let spec = request(&stage, "dir", &[], TIMEOUT)?;
    assert_eq!(spec.cwd, stage.work);
    assert!(spec.program.ends_with("powershell.exe"));
    assert_eq!(
        spec.env.get(std::ffi::OsStr::new("HOME")),
        Some(&stage.scratch.clone().into_os_string())
    );
    assert!(
        !spec
            .env
            .contains_key(std::ffi::OsStr::new("OPENAI_API_KEY"))
    );
    stage.close()
}

#[test]
fn command_results_are_collected_only_after_exit() -> io::Result<()> {
    let command = r#"$ErrorActionPreference='Stop'
$work = [Environment]::CurrentDirectory
[IO.File]::AppendAllText("$work\src\a", '追加')
[IO.File]::WriteAllText("$work\file with spaces", "a b")
$null = [IO.Directory]::CreateDirectory("$work\target")
[IO.File]::WriteAllBytes("$work\target\binary", [byte[]]@(0))
[Console]::Write('中文 "quoted"')
exit 7"#;
    let (update, files) = run(
        sample(),
        command,
        Workspace::CollectText,
        TIMEOUT,
        &[],
        || false,
    )?;
    assert_eq!(update.status, Some(7), "{update:?}");
    assert!(!update.unsupported, "{update:?}");
    assert_eq!(update.output, "中文 \"quoted\"");
    assert_eq!(
        files,
        [
            ("file with spaces".into(), "a b".into()),
            ("src/a".into(), "hello\r\nthere追加".into())
        ]
    );
    Ok(())
}

#[test]
fn a_missing_program_is_distinct_from_a_failed_check() -> io::Result<()> {
    for (script, expected) in [
        ("ievolve-missing-tool-782c; exit 0", 127),
        (
            "[Console]::Error.WriteLine('Command not found.'); exit 3",
            3,
        ),
        (
            "try { ievolve-missing-tool-782c } catch [System.Management.Automation.CommandNotFoundException] { exit 8 }",
            8,
        ),
    ] {
        // Negative lookup may scan all PowerShell modules on a cold machine.
        // Use the same bound as the memory check that depends on this status.
        let (update, files) = run(
            sample(),
            script,
            Workspace::Discard,
            Duration::from_secs(60),
            &[],
            || false,
        )?;
        assert_eq!(update.status, Some(expected), "{update:?}");
        assert!(files.is_empty());
    }
    Ok(())
}

#[test]
fn discard_and_failed_collection_return_no_writes() -> io::Result<()> {
    for (mode, script, expected) in [
        (
            Workspace::Discard,
            r#"[IO.File]::Delete("src\a"); exit 0"#,
            false,
        ),
        (
            Workspace::CollectText,
            r#"[IO.File]::Delete("src\a"); exit 0"#,
            true,
        ),
        (
            Workspace::CollectText,
            r#"[IO.File]::WriteAllBytes("binary",[byte[]]@(0,255)); exit 0"#,
            true,
        ),
        (
            Workspace::CollectText,
            r#"[IO.File]::WriteAllText(".env", "bad"); exit 0"#,
            true,
        ),
    ] {
        let (update, files) = run(sample(), script, mode, TIMEOUT, &[], || false)?;
        assert_eq!(update.status, Some(0), "{update:?}");
        assert_eq!(update.unsupported, expected, "{update:?}");
        assert!(files.is_empty());
    }
    Ok(())
}

#[test]
fn output_timeout_and_cancellation_are_bounded() -> io::Result<()> {
    let (update, files) = run(
        sample(),
        r#"[Console]::Write('x' * 200000); [IO.File]::WriteAllText("done", "ok")"#,
        Workspace::CollectText,
        TIMEOUT,
        &[],
        || false,
    )?;
    assert_eq!((update.status, update.output.len()), (Some(0), MAX_OUTPUT));
    assert!(update.output.ends_with(TRUNCATED));
    assert_eq!(files, [("done".into(), "ok".into())]);
    let script = r#"[IO.File]::WriteAllText("done", "ok"); [Threading.Thread]::Sleep(30000)"#;
    let start = Instant::now();
    let (update, files) = run(
        sample(),
        script,
        Workspace::CollectText,
        Duration::from_millis(1500),
        &[],
        || false,
    )?;
    assert_eq!(update.status, Some(124), "{update:?}");
    assert!(files.is_empty());
    let cancel = Instant::now();
    let result = run(
        sample(),
        script,
        Workspace::CollectText,
        TIMEOUT,
        &[],
        || cancel.elapsed() >= Duration::from_millis(800),
    );
    assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::Interrupted));
    assert!(start.elapsed() < Duration::from_secs(10));
    Ok(())
}

#[test]
#[ignore = "requires explicit Git, Node and Rust installation roots"]
fn developer_tools_can_start_in_the_working_copy() -> io::Result<()> {
    let tools = [
        "IEVOLVE_TEST_GIT",
        "IEVOLVE_TEST_NODE",
        "IEVOLVE_TEST_RUST_TOOLCHAIN",
    ]
    .map(|name| env::var(name).map_err(|_| io::Error::other(name)))
    .into_iter()
    .collect::<io::Result<Vec<_>>>()?;
    let pins = ToolPins::open(&tools)?;
    assert_eq!(pins.identities().len(), tools.len());
    let files = vec![
        (
            "Cargo.toml".into(),
            "[workspace]\n[package]\nname='demo'\nversion='0.1.0'\nedition='2024'\n".into(),
        ),
        ("src/main.rs".into(), "fn main(){}".into()),
    ];
    let script = r#"$ErrorActionPreference='Stop'
git init --quiet
if ($LASTEXITCODE -ne 0) { exit 11 }
node -p '7 * 6'
if ($LASTEXITCODE -ne 0) { exit 12 }
$env:RUSTC=(Get-Command rustc.exe).Source
cargo check --offline --quiet
exit $LASTEXITCODE"#;
    let (update, changes) = run(
        files,
        script,
        Workspace::Discard,
        Duration::from_secs(30),
        &tools,
        || false,
    )?;
    assert_eq!(update.status, Some(0), "{update:?}");
    assert!(update.output.contains("42"), "{update:?}");
    assert!(changes.is_empty());
    Ok(())
}

#[test]
fn cancelling_a_controller_reaps_its_descendant() -> io::Result<()> {
    let stage = Stage::new(&vec![], &|| false)?;
    let command = r#"$ErrorActionPreference='Stop'
$code = '$file=[IO.File]::Create("held"); [Threading.Thread]::Sleep(30000)'
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
$null = Start-Process "$PSHOME\powershell.exe" -ArgumentList "-NoProfile -NonInteractive -EncodedCommand $encoded" -WindowStyle Hidden -PassThru
[Threading.Thread]::Sleep(30000)"#;
    let spec = request(&stage, command, &[], TIMEOUT)?;
    let child = start(spec, false)?;
    let held = stage.work.join("held");
    let begin = Instant::now();
    while !held.try_exists()? && !child.is_finished() && begin.elapsed() < Duration::from_secs(7) {
        thread::sleep(POLL);
    }
    assert!(
        held.try_exists()?,
        "{}",
        String::from_utf8_lossy(&child.output_since(0)?)
    );
    assert!(std::fs::File::open(&held).is_err());
    child.cancel();
    let report = child.wait()?;
    assert_eq!(report.outcome, Outcome::Cancelled);
    drop(std::fs::File::open(&held)?);
    stage.close()
}

#[test]
fn a_named_stream_invalidates_every_change() -> io::Result<()> {
    let command = r#"$ErrorActionPreference='Stop'
[IO.File]::WriteAllText("valid", "new")
Set-Content -LiteralPath 'src\a' -Stream 'metadata' -Value 'hidden'
[Console]::Write('done')"#;
    let (update, files) = run(
        sample(),
        command,
        Workspace::CollectText,
        TIMEOUT,
        &[],
        || false,
    )?;
    assert_eq!(update.output, "done", "{update:?}");
    assert!(update.unsupported && files.is_empty(), "{update:?}");
    Ok(())
}

#[test]
fn unavailable_protocols_do_not_invoke_a_command_or_a_broker() {
    let broker = |_: &str| -> (u16, Vec<u8>) { panic!("unexpected proxy request") };
    let unsupported =
        crate::run_proxied(sample(), "exit 0", false, TIMEOUT, &[], || false, &broker);
    assert!(matches!(unsupported, Err(e) if e.kind() == io::ErrorKind::Unsupported));
    let hook = crate::run_hook(sample(), "exit 0", "{}", false, TIMEOUT, &[], || false);
    assert!(matches!(hook, Err(e) if e.kind() == io::ErrorKind::Unsupported));
    let stopped = crate::spawn_cancellable(sample(), "exit 0", false, &[], || true);
    assert!(matches!(stopped, Err(e) if e.kind() == io::ErrorKind::Interrupted));
    assert!(crate::unusable_tools(&["/opt/node".into()]).is_ok_and(|paths| paths.len() == 1));
}

#[test]
fn local_powershell_uses_staged_files_and_checks_overlapping_tools() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let original = temp.path().join("not-the-current-directory");
    std::fs::create_dir(&original)?;
    let secret = original.join("excluded");
    std::fs::write(&secret, "private")?;
    let project = || crate::ProjectCommands::new(&original, &[]);
    // An approved local process has ambient access. A project copy is
    // for staging relative writes, not an operating system access boundary.
    let command = format!(
        r#"if ([IO.File]::ReadAllText('{}') -ne 'private') {{exit 8}}
[Console]::Write([IO.File]::ReadAllText('src\a'))"#,
        text(&secret)?.replace('\'', "''"),
    );
    let update = project()
        .spawn(sample(), &command, false, || false)?
        .wait()?;
    assert_eq!(update.status, Some(0), "{update:?}");
    assert_eq!(update.output, "hello\r\nthere");
    let (edit, files) = project().run(
        sample(),
        r#"[IO.File]::WriteAllText("result","ok")"#,
        true,
        TIMEOUT,
        || false,
    )?;
    assert_eq!(edit.status, Some(0));
    assert_eq!(files, [("result".into(), "ok".into())]);
    assert_eq!(std::fs::read_to_string(&secret)?, "private");
    assert!(!original.join("result").try_exists()?);
    // A project may arrive through a short TEMP path. Use a valid full
    // grant so the rejection specifically proves the overlap check ran.
    let overlap = [winsafe::GetLongPathName(&text(&original)?).map_err(|_| unavailable())?];
    assert!(staging::tool(&overlap[0]).is_ok());
    let granted = crate::ProjectCommands::new(&original, &overlap).run(
        sample(),
        "exit 0",
        false,
        TIMEOUT,
        || false,
    );
    assert!(matches!(granted,Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
    Ok(())
}

#[test]
fn background_io_and_stop_keep_ownership_of_the_private_tree() -> io::Result<()> {
    let script = r#"[Console]::Write('ready'); $line=[Console]::ReadLine(); [Console]::Write($line); [Threading.Thread]::Sleep(30000)"#;
    let mut job = crate::spawn_files(sample(), script, true)?;
    let start = Instant::now();
    let mut output = String::new();
    while !output.contains("ready") && start.elapsed() < TIMEOUT {
        output.push_str(&job.poll()?.output);
        thread::sleep(POLL);
    }
    assert_eq!(output, "ready");
    job.send("go\n")?;
    while !output.contains("go") && start.elapsed() < TIMEOUT {
        output.push_str(&job.poll()?.output);
        thread::sleep(POLL);
    }
    assert_eq!(output, "readygo");
    assert_eq!(job.stop()?.status, Some(130));
    Ok(())
}
