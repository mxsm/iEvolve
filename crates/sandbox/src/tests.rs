use super::{
    linux::{HOST, tool_path},
    *,
};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

#[test]
fn invalid_hook_input_and_exhausted_limits_prevent_dispatch() {
    let probe = |input: &str, budget, stop| {
        run_hook(vec![], "exit 0", input, false, budget, &[], || stop)
            .err()
            .map(|e| e.kind())
    };
    let huge = format!(r#"{{"data":"{}"}}"#, "字".repeat(22_000));
    for input in ["", "null", "[]", "{}\n{}", "{", &huge] {
        assert_eq!(
            probe(input, Duration::from_secs(5), false),
            Some(io::ErrorKind::InvalidInput)
        );
    }
    assert_eq!(
        probe("{}", Duration::ZERO, false),
        Some(io::ErrorKind::TimedOut)
    );
    assert_eq!(
        probe("{}", Duration::ZERO, true),
        Some(io::ErrorKind::Interrupted)
    );
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn hook_stdin_is_literal_and_only_private_writes_are_proposed() -> io::Result<()> {
    let input = r#"{
  "command": "touch forged; $(touch expanded) `touch injected` '$HOME' | exit 7",
  "message": "引号 \" and newline\n and nul\u0000",
  "proxy": true
}"#;
    let files = vec![("sample".into(), "before".into())];
    let command = r#"set -eu
test "$(hostname)" = sandbox
test ! -e /mnt/c
test ! -e /usr/lib/wsl
test -z "${HTTP_PROXY-}${http_proxy-}${HTTPS_PROXY-}${https_proxy-}${OPENAI_API_KEY-}"
test "$(cat sample)" = before
printf diagnostic >&2
cat
test -z "$(cat)"
printf after > sample"#;
    for collect in [true, false] {
        let (update, changes) = run_hook(
            files.clone(),
            command,
            input,
            collect,
            Duration::from_secs(15),
            &[],
            || false,
        )?;
        assert_eq!(update.status, Some(0));
        assert_eq!(update.output, input);
        assert!(!update.unsupported);
        if collect {
            assert_eq!(changes, [("sample".into(), "after".into())]);
        } else {
            assert!(changes.is_empty());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn hook_timeout_and_cancellation_discard_pending_writes() -> io::Result<()> {
    let command = "cat; echo partial > pending; sleep 30";
    let start = Instant::now();
    let (update, changes) = run_hook(
        vec![],
        command,
        "{}",
        true,
        Duration::from_secs(2),
        &[],
        || false,
    )?;
    assert_eq!(update.status, Some(124));
    assert!(update.output.starts_with("{}") && update.output.contains("time limit"));
    assert!(changes.is_empty());
    assert!(start.elapsed() < Duration::from_secs(15));
    let start = Instant::now();
    let result = run_hook(
        vec![],
        command,
        "{}",
        true,
        Duration::from_secs(20),
        &[],
        || start.elapsed() >= Duration::from_secs(1),
    );
    assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::Interrupted));
    assert!(start.elapsed() < Duration::from_secs(10));
    Ok(())
}

#[test]
fn cancellation_precedes_dispatch_even_without_a_backend() {
    assert!(matches!(
        spawn_cancellable(vec![], "", false, &[], || true),
        Err(e) if e.kind() == io::ErrorKind::Interrupted
    ));
    assert!(matches!(
        run_cancellable(vec![], "", true, Duration::ZERO, &[], || true),
        Err(e) if e.kind() == io::ErrorKind::Interrupted
    ));
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn interrupt_discards_private_changes_and_stops_a_check() {
    for collect in [true, false] {
        let start = Instant::now();
        let result = run_cancellable(
            vec![],
            "echo pending > scratch; sleep 6",
            collect,
            Duration::from_secs(8),
            &[],
            || start.elapsed() > Duration::from_millis(500),
        );
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::Interrupted));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn probing_liveness_does_not_consume_background_output() -> io::Result<()> {
    let mut job = spawn_files(vec![], "printf done", true)?;
    let start = Instant::now();
    while !job.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::sleep(POLL);
    }
    let result = job.poll()?;
    assert_eq!(result.status, Some(0));
    assert_eq!(result.output, "done");
    Ok(())
}

#[test]
fn a_missing_backend_never_runs_the_command() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut spec = launcher("run", &[])?;
    spec.program = tmp.path().join("missing");
    spec.cwd = tmp.path().into();
    assert!(launch(spec, vec![], "echo unsafe > marker", false, &|| false).is_err());
    assert!(!tmp.path().join("marker").try_exists()?);
    Ok(())
}

#[test]
fn memory_snapshots_require_safe_bounded_names_and_text() {
    for path in [
        "/absolute",
        "../escape",
        "a/../b",
        "a/./b",
        "a//b",
        "C:path",
        "a\\b",
        "a\nb",
        "",
    ] {
        assert!(snapshot::validate(&[(path.into(), "safe".into())]).is_err());
    }
    assert!(snapshot::validate(&[("a".into(), "binary\0".into())]).is_err());
    assert!(snapshot::validate(&[("a".into(), "".into()), ("a".into(), "".into())]).is_err());
    assert!(snapshot::validate(&vec![("a".into(), String::new()); 2049]).is_err());
    assert!(snapshot::validate(&[("a".into(), "x".repeat(32 * 1024 * 1024 + 1))]).is_err());
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn memory_files_are_data_and_do_not_expose_host_mounts() -> io::Result<()> {
    let files = vec![
        ("a/command $(echo BAD);'".into(), "✓".into()),
        ("empty".into(), "".into()),
    ];
    let command = r#"set -eu
test ! -e /usr/lib/wsl
test ! -e /usr/local
test -f empty && test ! -s empty
test "$(hostname)" = sandbox
if grep -qE 'drvfs|/mnt/[a-z]/' /proc/self/mountinfo; then exit 5; fi
cat a/*"#;
    let result = spawn_files(files, command, false)?.wait()?;
    assert_eq!(result.status, Some(0));
    assert_eq!(result.output, "✓");
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn supports_the_full_snapshot_entry_budget() -> io::Result<()> {
    let files = (0..2048)
        .map(|i| (format!("src/d{i}/file"), i.to_string()))
        .collect();
    let result = spawn_files(files, "cat src/d2047/file", false)?.wait()?;
    assert_eq!(result.status, Some(0));
    assert_eq!(result.output, "2047");
    Ok(())
}

#[test]
fn tool_folders_are_plain_absolute_linux_paths() {
    for path in [
        "opt/rust",
        "/",
        "/opt/",
        "/opt/../etc",
        "/opt/./rust",
        "/opt//rust",
        "/opt/a b",
        "/opt/a:b",
        "/opt/$(id)",
        "/opt/\"x",
        "/opt/a\nb",
        "C:\\rust",
        "",
    ] {
        assert!(!tool_path(path), "{path}");
        assert!(launcher("run", &[path.into()]).is_err(), "{path}");
    }
    assert!(tool_path(
        "/home/me/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu"
    ));
    assert!(launcher("run", &vec!["/opt/rust".into(); MAX_TOOLS + 1]).is_err());
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn chosen_tool_folders_are_read_only_and_unsafe_ones_are_refused() -> io::Result<()> {
    let unsafe_paths: Vec<_> = [
        "/etc/ssl",
        "/home/someone",
        "/mnt/c/Windows",
        "/usr/bin",
        "/usr/lib/wsl/lib",
        "/usr/share/missing-folder",
        "/opt/tool/.ssh",
        // A link to /var/lib/dbus or a file, never a real folder.
        "/usr/share/dpkg/cputable",
        "/opt/bad name",
    ]
    .map(String::from)
    .into();
    let mut refused = unusable_tools(&unsafe_paths)?;
    refused.sort();
    let mut expected = unsafe_paths.clone();
    expected.sort();
    assert_eq!(refused, expected);

    // Every Debian or Ubuntu system has this folder, and it is not mounted
    // by default.
    let tools = vec!["/usr/share/dpkg".to_owned()];
    assert!(unusable_tools(&tools)?.is_empty());
    let command = r#"test -s /usr/share/dpkg/cputable || exit 1
if touch /usr/share/dpkg/new 2>/dev/null; then exit 2; fi
test ! -e /usr/share/doc || exit 3
echo visible"#;
    for collect in [true, false] {
        let (update, _) = run_cancellable(
            vec![],
            command,
            collect,
            Duration::from_secs(20),
            &tools,
            || false,
        )?;
        assert_eq!(
            (update.output.as_str(), update.status),
            ("visible\n", Some(0))
        );
    }
    let read_only = spawn_cancellable(vec![], command, false, &tools, || false)?.wait()?;
    assert_eq!(read_only.status, Some(0));
    // A folder that is no longer safe is left out at launch.
    let stale = vec!["/usr/share/missing-folder".to_owned()];
    let result = spawn_cancellable(vec![], "echo runs", false, &stale, || false)?.wait()?;
    assert_eq!(result.output, "runs\n");
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap and GCC in the Linux environment"]
fn an_installed_c_compiler_works() -> io::Result<()> {
    let source = "#include <stdio.h>\nint main(void) { puts(\"built\"); return 0; }\n";
    let (update, _) = run_writable(
        vec![("main.c".into(), source.into())],
        "cc -o /tmp/app main.c && /tmp/app",
        false,
    )?;
    assert_eq!(
        (update.output.as_str(), update.status),
        ("built\n", Some(0))
    );
    Ok(())
}

// Set the variable to an installed Linux toolchain, for example
// /home/me/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu.
#[test]
#[ignore = "requires Bubblewrap, GCC and IEVOLVE_TEST_RUST_TOOLCHAIN"]
fn a_rust_toolchain_runs_the_real_project_tests() -> Result<(), Box<dyn std::error::Error>> {
    let toolchain = std::env::var("IEVOLVE_TEST_RUST_TOOLCHAIN")?;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/strsim");
    let mut files = Vec::new();
    for name in [
        "Cargo.toml",
        "src/lib.rs",
        "tests/lib.rs",
        "tests/regression.rs",
    ] {
        files.push((name.into(), fs::read_to_string(root.join(name))?));
    }
    let (update, _) = run_cancellable(
        files,
        "cargo test --offline --no-fail-fast 2>&1",
        false,
        Duration::from_secs(60),
        &[toolchain],
        || false,
    )?;
    // The fixture keeps the real defect, so both regression tests must fail.
    assert_eq!(update.status, Some(101), "{}", update.output);
    assert!(
        update.output.contains("FAILED. 0 passed; 2 failed"),
        "{}",
        update.output
    );
    Ok(())
}

#[test]
fn refuses_missing_or_linked_snapshots_and_empty_commands() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("snapshot");
    assert!(spawn(&root, "exit 0", false).is_err());
    fs::create_dir(&root)?;
    assert!(spawn(&root, " ", false).is_err());
    let outside = tmp.path().join("outside");
    fs::write(&outside, "private")?;
    fs::hard_link(&outside, root.join("linked"))?;
    assert!(spawn(&root, "exit 0", false).is_err());
    fs::remove_file(root.join("linked"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("link"))?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&outside, root.join("link"))?;
    assert!(spawn(&root, "exit 0", false).is_err());
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn self_check_runs_all_four_probes() -> io::Result<()> {
    self_check()
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn snapshot_and_host_are_isolated() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    fs::create_dir(tmp.path().join("src"))?;
    let file = tmp.path().join("src/read me");
    fs::write(&file, "original\n")?;
    let command = r#"set -eu
test "$(cat 'src/read me')" = 'original'
test "$PWD" = /workspace
test -z "$(env | grep -E 'KEY|SECRET|TOKEN|PROXY|WSL' || true)"
test ! -e /mnt && test ! -e /run && test ! -e /root
test ! -e "$HOME/.ssh"
if (echo replace > 'src/read me') 2>/dev/null; then exit 1; fi
if (echo new > created) 2>/dev/null; then exit 2; fi
if (mkdir /escape) 2>/dev/null; then exit 3; fi
if unshare -Ur true 2>/dev/null; then exit 4; fi
printf "ok\n"; printf "stderr\n" >&2; exit 9"#;
    let result = spawn(tmp.path(), command, false)?.wait()?;
    assert_eq!(result.status, Some(9), "{result:?}");
    assert_eq!(result.output, "ok\nstderr\n");
    assert_eq!(fs::read_to_string(file)?, "original\n");
    assert!(!tmp.path().join("created").exists());
    Ok(())
}

fn ready(job: &mut Job) -> io::Result<()> {
    let mut seen = String::new();
    let start = Instant::now();
    while !seen.contains("ready") {
        let next = job.poll()?;
        assert_eq!(next.status, None, "{next:?}");
        seen.push_str(&next.output);
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(10));
    }
    assert!(job.poll()?.output.is_empty());
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn background_input_stop_and_incremental_output() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut first = spawn(
        tmp.path(),
        "printf ready; read -r value; printf '%s' \"$value\"",
        true,
    )?;
    ready(&mut first)?;
    let mut other = spawn(tmp.path(), "printf ready; sleep 30", true)?;
    ready(&mut other)?;
    assert_ne!(other.stop()?.status, Some(0));
    first.send("世界\n")?;
    let update = first.wait()?;
    assert_eq!(update.output, "世界");
    assert_eq!(update.status, Some(0));
    let output = spawn(tmp.path(), "yes X | head -c 300000", false)?.wait()?;
    assert_eq!(output.status, Some(0));
    assert!(output.output.len() <= 65536 && output.output.contains("truncated"));
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
fn invalid_utf8_cannot_expand_beyond_the_output_budget() -> io::Result<()> {
    let mut spec = launcher("run", &[])?;
    spec.env
        .insert("IEVOLVE_TEST_FAKE_KEY".into(), "synthetic".into());
    let command = r#"test -z "$IEVOLVE_TEST_FAKE_KEY" || exit 3
python3 -I -B -S -c 'import sys; sys.stdout.buffer.write(bytes([255]) * 40000)'"#;
    let result = launch(spec, vec![], command, false, &|| false)?.wait()?;
    assert_eq!(result.status, Some(0));
    assert!(result.output.len() <= MAX_OUTPUT && result.output.ends_with(TRUNCATED));
    Ok(())
}

// Resolve only the descendants of this test's bridge. Hold pidfds before
// cancellation, so neither PID reuse nor an unobserved child can yield a pass.
const MONITOR: &str = r#"
import os, pathlib, select, sys, time
root = int(sys.argv[1])
deadline = time.monotonic() + 4
def proc(pid):
    return pathlib.Path('/proc') / str(pid)
if sys.argv[2].encode() not in (proc(root) / 'cmdline').read_bytes().split(b'\0'):
    sys.exit(1)
handles = {}
poll = select.poll()
while True:
    queue = [root]
    while queue:
        pid = queue.pop()
        if pid not in handles:
            handles[pid] = os.pidfd_open(pid)
            poll.register(handles[pid], select.POLLIN)
        children = proc(pid) / 'task' / str(pid) / 'children'
        queue.extend(int(c) for c in children.read_text().split())
    if len(handles) >= 6:
        break
    if time.monotonic() >= deadline:
        sys.exit(2)
    time.sleep(0.01)
if poll.poll(0):
    sys.exit(3)
print('monitor-ready')
deadline = time.monotonic() + 6
while handles and time.monotonic() < deadline:
    for fd, _ in poll.poll(100):
        poll.unregister(fd)
        handles = {pid: handle for pid, handle in handles.items() if handle != fd}
if handles:
    sys.exit(4)
"#;

fn monitor(pid: &str, token: &str) -> io::Result<Process> {
    let mut spec = launcher("probe", &[])?;
    spec.args.truncate(spec.args.len() - 2);
    spec.args
        .extend([MONITOR, pid, token].map(std::ffi::OsString::from));
    let watcher = Process::spawn(spec)?;
    let start = Instant::now();
    while !watcher.output_since(0)?.starts_with(b"monitor-ready") {
        if watcher.is_finished() || start.elapsed() > Duration::from_secs(8) {
            panic!("monitor startup: {:?}", watcher.wait()?.outcome);
        }
        thread::sleep(POLL);
    }
    Ok(watcher)
}

fn tree_bridge(token: &str, mode: &str) -> io::Result<(Process, String)> {
    let mut spec = launcher(mode, &[])?;
    let source = spec.args.len() - 2;
    // The diagnostic PID goes only to the test parent, never to the command.
    spec.args[source] = format!("import os\nprint(os.getpid())\n{HOST}").into();
    spec.args.push(token.into());
    let process = Process::spawn(spec)?;
    let command = r#"exec python3 -I -B -S -c '
import os, time
if os.fork() == 0:
    os.setsid()
    if os.fork() == 0:
        print("ready", flush=True)
time.sleep(30)
'"#;
    let wire;
    let command = if mode == "stdio" {
        wire = serde_json::to_string(&(
            ["/bin/sh", "-c", command],
            std::collections::BTreeMap::<String, String>::new(),
        ))?;
        &wire
    } else {
        command
    };
    let mut bytes = serde_json::to_vec(&(
        command,
        matches!(mode, "run" | "stdio"),
        Vec::<(String, String)>::new(),
        None::<u64>,
    ))?;
    bytes.push(b'\n');
    process.send(&bytes)?;
    let start = Instant::now();
    loop {
        let bytes = process.output_since(0)?;
        if let Some(index) = bytes.iter().position(|b| *b == b'\n') {
            let pid = String::from_utf8_lossy(&bytes[..index]).into_owned();
            return Ok((process, pid));
        }
        if start.elapsed() > Duration::from_secs(10) {
            return Err(unavailable());
        }
        thread::sleep(POLL);
    }
}

fn tree(token: &str) -> io::Result<(Job, String)> {
    let (process, pid) = tree_bridge(token, "run")?;
    let mut job = started(process, true, pid.len() + 1, &|| false)?;
    ready(&mut job)?;
    Ok((job, pid))
}

#[test]
#[ignore = "requires Bubblewrap, Python and Linux pidfds"]
fn interrupt_while_waiting_reaps_the_owned_tree() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let token = dir
        .path()
        .file_name()
        .ok_or_else(unavailable)?
        .to_string_lossy();
    let (job, pid) = tree(&token)?;
    let watcher = monitor(&pid, &token)?;
    let start = Instant::now();
    let result = job.wait_cancellable(|| start.elapsed() >= Duration::from_millis(20));
    assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::Interrupted));
    assert_eq!(watcher.wait()?.outcome, Outcome::Exited(0));
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap, Python and Linux pidfds"]
fn dropping_writable_bridge_reaps_detached_descendants() -> io::Result<()> {
    for mode in ["collect", "discard"] {
        let dir = tempfile::tempdir()?;
        let token = dir
            .path()
            .file_name()
            .ok_or_else(unavailable)?
            .to_string_lossy();
        let (process, pid) = tree_bridge(&token, mode)?;
        let watcher = monitor(&pid, &token)?;
        drop(process);
        assert_eq!(watcher.wait()?.outcome, Outcome::Exited(0));
    }
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap, Python and Linux pidfds"]
fn cancelling_and_dropping_reap_detached_descendants() -> io::Result<()> {
    for cancel in [true, false] {
        let dir = tempfile::tempdir()?;
        let token = dir
            .path()
            .file_name()
            .ok_or_else(unavailable)?
            .to_string_lossy();
        let (job, pid) = tree(&token)?;
        let watcher = monitor(&pid, &token)?;
        if cancel {
            assert_ne!(job.stop()?.status, Some(0));
        } else {
            drop(job);
        }
        assert_eq!(watcher.wait()?.outcome, Outcome::Exited(0));
    }
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap, Python and Linux pidfds"]
fn killing_the_owner_reaps_detached_descendants() -> io::Result<()> {
    const TEST_ROOT: &str = "IEVOLVE_TEST_SANDBOX_ROOT";
    if let Some(root) = std::env::var_os(TEST_ROOT) {
        let dir = Path::new(&root);
        assert_eq!(
            std::env::current_dir()?.canonicalize()?,
            dir.canonicalize()?
        );
        let token = dir.file_name().ok_or_else(unavailable)?.to_string_lossy();
        let (_job, pid) = tree(&token)?;
        fs::write("pid-ready", pid)?;
        fs::rename("pid-ready", "pid")?;
        thread::sleep(Duration::from_secs(25));
        panic!("the owner was not killed");
    }
    let dir = tempfile::tempdir()?;
    let token = dir
        .path()
        .file_name()
        .ok_or_else(unavailable)?
        .to_string_lossy();
    let mut owner = std::process::Command::new(std::env::current_exe()?)
        .current_dir(dir.path())
        .env(TEST_ROOT, dir.path())
        .args([
            "--ignored",
            "--exact",
            "tests::killing_the_owner_reaps_detached_descendants",
        ])
        .spawn()?;
    let start = Instant::now();
    let pid_path = dir.path().join("pid");
    while !pid_path.exists() && start.elapsed() < Duration::from_secs(15) {
        if owner.try_wait()?.is_some() {
            return Err(unavailable());
        }
        thread::sleep(POLL);
    }
    let watcher = fs::read_to_string(pid_path).and_then(|pid| monitor(&pid, &token));
    owner.kill()?;
    assert!(!owner.wait()?.success());
    assert_eq!(watcher?.wait()?.outcome, Outcome::Exited(0));
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap and Linux pidfds"]
fn dropping_stdio_bridge_reaps_server_and_detached_descendants() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let token = dir
        .path()
        .file_name()
        .ok_or_else(unavailable)?
        .to_string_lossy();
    let (process, pid) = tree_bridge(&token, "stdio")?;
    let watcher = monitor(&pid, &token)?;
    drop(process);
    assert_eq!(watcher.wait()?.outcome, Outcome::Exited(0));
    Ok(())
}
