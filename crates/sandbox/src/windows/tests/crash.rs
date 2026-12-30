use super::*;
use std::{
    fs::{self, File},
    path::PathBuf,
    process::{Child, Command},
};

const INSIDE: &str = "IEVOLVE_TEST_MXC_CRASH_CONTROLLER";
const DEADLINE: Duration = Duration::from_secs(35);
const TREE: &str = r#"$ErrorActionPreference='Stop'
$depth = [int]$env:TEST_DEPTH
$lock = [IO.File]::Create("held-$depth")
if ($depth -lt 2) {
    $env:TEST_DEPTH = $depth + 1
    $body = [IO.File]::ReadAllText("tree.ps1")
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($body))
    $null = Start-Process "$PSHOME\powershell.exe" -ArgumentList "-NoProfile -NonInteractive -EncodedCommand $encoded" -WindowStyle Hidden -PassThru
}
[Threading.Thread]::Sleep(60000)
$lock.Close()"#;

fn victim() -> io::Result<()> {
    let files = vec![("tree.ps1".into(), TREE.into())];
    let project = env::current_dir()?;
    let (report, _) = run_scoped(
        files,
        TREE,
        Workspace::CollectText,
        Duration::from_secs(60),
        &[],
        || false,
        Some(&project),
    )?;
    Err(io::Error::other(format!("controller survived: {report:?}")))
}

fn locked(path: &Path) -> io::Result<bool> {
    match File::open(path) {
        Ok(_) => Ok(false),
        Err(e) if e.raw_os_error() == Some(32) => Ok(true), // ERROR_SHARING_VIOLATION
        Err(e) => Err(e),
    }
}

fn wait_for_tree(local: &Path, controller: &mut Child) -> io::Result<PathBuf> {
    let cache = local.join(lease::CACHE);
    let begin = Instant::now();
    while begin.elapsed() < DEADLINE {
        if let Some(status) = controller.try_wait()? {
            return Err(io::Error::other(format!("early controller exit: {status}")));
        }
        for entry in fs::read_dir(&cache)? {
            let root = entry?.path();
            let work = root.join("work");
            if work.join("held-2").try_exists()?
                && locked(&work.join("held-0"))?
                && locked(&work.join("held-1"))?
                && locked(&work.join("held-2"))?
            {
                return Ok(root);
            }
        }
        thread::sleep(POLL);
    }
    Err(io::Error::other("three live generations were not observed"))
}

#[test]
#[ignore = "requires native Windows process containers"]
fn abrupt_exit_releases_the_entire_tree() -> io::Result<()> {
    if env::var_os(INSIDE).is_some() {
        return victim();
    }
    let local = absolute(&env::var_os("LOCALAPPDATA").ok_or_else(unavailable)?)?;
    let temp = tempfile::tempdir_in(local)?;
    let original = temp.path().join("project");
    fs::create_dir(&original)?;
    fs::write(original.join("tree.ps1"), TREE)?;
    let live = Stage::prepare(temp.path(), &sample(), &|| false)?;
    let spec = request(
        &live,
        Workspace::ReadOnly,
        r#"[Console]::Write([Console]::ReadLine())"#,
        &[],
        Duration::from_secs(60),
    )?;
    let other = start(spec, true, false)?;
    let mut child = Command::new(env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "windows::tests::crash::abrupt_exit_releases_the_entire_tree",
            "--nocapture",
        ])
        .env(INSIDE, "1")
        .env("LOCALAPPDATA", temp.path())
        .current_dir(&original)
        .spawn()?;
    let observed = wait_for_tree(temp.path(), &mut child);
    // Kill exactly the test controller we started. No PID lookup and no Drop.
    let killed = child.kill();
    let status = child.wait()?;
    let root = observed?;
    killed?;
    assert!(!status.success());
    let begin = Instant::now();
    for n in 0..=2 {
        let file = root.join("work").join(format!("held-{n}"));
        while locked(&file)? {
            assert!(begin.elapsed() < Duration::from_secs(5), "survivor {n}");
            thread::sleep(POLL);
        }
    }
    assert_eq!(fs::read_dir(&original)?.count(), 1);
    assert_eq!(fs::read_to_string(original.join("tree.ps1"))?, TREE);
    assert!(root.try_exists()?);
    let next = Stage::prepare(temp.path(), &sample(), &|| false)?;
    assert!(!root.try_exists()?);
    assert_eq!(
        fs::read_to_string(live.work.join("src/a"))?,
        "hello\r\nthere"
    );
    other.send(b"still here\n")?;
    let report = other.wait()?;
    assert_eq!(report.outcome, Outcome::Exited(0));
    assert_eq!(report.output, b"still here");
    live.close()?;
    next.close()?;
    temp.close()
}

#[test]
#[ignore = "requires native Windows process containers"]
fn concurrent_jobs_cannot_read_or_modify_each_others_copies() -> io::Result<()> {
    let first = Stage::new(&sample(), &|| false)?;
    let second = Stage::new(&sample(), &|| false)?;
    assert!(staging::tool(&text(&first.work)?).is_err());
    fs::write(first.scratch.join("keep"), "separate")?;
    let mut spec = request(
        &second,
        Workspace::CollectText,
        r#"$ErrorActionPreference = 'Stop'
foreach ($path in $env:WORK_FILE, $env:TEMP_FILE) {
    try { $null = [IO.File]::ReadAllBytes($path); exit 2 } catch [UnauthorizedAccessException] {}
    try { [IO.File]::WriteAllText($path,'other'); exit 3 } catch [UnauthorizedAccessException] {}
}
[IO.File]::WriteAllText('own','ok')"#,
        &[],
        TIMEOUT,
    )?;
    spec.environment.as_mut().ok_or_else(unavailable)?.extend([
        ("WORK_FILE".into(), text(&first.work.join("src/a"))?),
        ("TEMP_FILE".into(), text(&first.scratch.join("keep"))?),
    ]);
    let report = start(spec, false, false)?.wait()?;
    assert_eq!(
        report.outcome,
        Outcome::Exited(0),
        "{}",
        String::from_utf8_lossy(&report.output)
    );
    assert_eq!(fs::read(first.work.join("src/a"))?, b"hello\r\nthere");
    assert_eq!(fs::read(first.scratch.join("keep"))?, b"separate");
    assert_eq!(fs::read(second.work.join("own"))?, b"ok");
    first.close()?;
    second.close()
}
