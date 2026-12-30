use super::*;

type Files = Vec<(String, String)>;

type Broker<'a> = dyn Fn(&str) -> (u16, Vec<u8>) + 'a;
enum Channel<'a> {
    Closed,
    Hook(&'a str),
    Proxy(&'a Broker<'a>),
}

/// Run a user hook with one bounded JSON object on stdin and no proxy.
pub fn run_hook(
    files: Files,
    command: &str,
    input: &str,
    collect_changes: bool,
    remaining: Duration,
    tools: &[String],
    cancelled: impl Fn() -> bool,
) -> io::Result<(Update, Files)> {
    run(
        files,
        command,
        collect_changes,
        remaining,
        tools,
        cancelled,
        Channel::Hook(input),
    )
}

/// Sent in place of the number of changes. Keep in step with writable.py.
const UNSUPPORTED: u32 = u32::MAX;

/// Run in a disposable workspace. The caller must authorize and
/// revalidate each proposed write against the current project before use.
pub fn run_writable(
    files: Files,
    command: &str,
    collect_changes: bool,
) -> io::Result<(Update, Files)> {
    run_bounded(files, command, collect_changes, Duration::from_secs(60))
}

pub fn run_bounded(
    files: Files,
    command: &str,
    collect_changes: bool,
    remaining: Duration,
) -> io::Result<(Update, Files)> {
    run_cancellable(files, command, collect_changes, remaining, &[], || false)
}

/// An interrupted command never returns a partial proposal for publication.
/// Mount the user's tool folders read-only and add their programs to PATH.
pub fn run_cancellable(
    files: Files,
    command: &str,
    collect_changes: bool,
    remaining: Duration,
    tools: &[String],
    cancelled: impl Fn() -> bool,
) -> io::Result<(Update, Files)> {
    run(
        files,
        command,
        collect_changes,
        remaining,
        tools,
        cancelled,
        Channel::Closed,
    )
}

/// A single foreground command can request up to eight HTTP GETs. The host
/// broker authorizes each absolute URL and owns its own network timeout.
/// An empty URL is an audit notification for a rejected method or request.
pub fn run_proxied(
    files: Files,
    command: &str,
    collect_changes: bool,
    remaining: Duration,
    tools: &[String],
    cancelled: impl Fn() -> bool,
    broker: &dyn Fn(&str) -> (u16, Vec<u8>),
) -> io::Result<(Update, Files)> {
    run(
        files,
        command,
        collect_changes,
        remaining,
        tools,
        cancelled,
        Channel::Proxy(broker),
    )
}

/// A command that changes the project should be short. Checks and plan-mode
/// commands discard their files and may build and test the whole project.
pub(super) fn time_limit(collect_changes: bool, remaining: Duration) -> Duration {
    Duration::from_secs(if collect_changes { 60 } else { 600 }).min(remaining)
}

fn run(
    files: Files,
    command: &str,
    collect_changes: bool,
    remaining: Duration,
    tools: &[String],
    cancelled: impl Fn() -> bool,
    channel: Channel<'_>,
) -> io::Result<(Update, Files)> {
    check(&cancelled)?;
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let (broker, input) = match channel {
        Channel::Closed => (None, None),
        Channel::Proxy(broker) => (Some(broker), None),
        Channel::Hook(data) => {
            if data.len() > 64 * 1024
                || !serde_json::from_str::<serde_json::Value>(data).is_ok_and(|v| v.is_object())
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            (None, Some(data))
        }
    };
    #[cfg(not(target_os = "linux"))]
    {
        if broker.is_some() || input.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "proxy and hook protocols require the Linux sandbox",
            ));
        }
        let limit = time_limit(collect_changes, remaining);
        #[cfg(windows)]
        {
            let mode = if collect_changes {
                windows::Workspace::CollectText
            } else {
                windows::Workspace::Discard
            };
            windows::run(files, command, mode, limit, tools, cancelled)
        }
        #[cfg(not(windows))]
        {
            let _ = (files, command, tools, limit);
            Err(io::ErrorKind::Unsupported.into())
        }
    }
    #[cfg(target_os = "linux")]
    {
        validate(&files)?;
        let mode = match (broker.is_some(), collect_changes) {
            (true, true) => "proxy-collect",
            (true, false) => "proxy-discard",
            (false, true) => "collect",
            (false, false) => "discard",
        };
        let mut spec = launcher(mode, tools)?;
        // The bridge stops the command itself, so its output is kept. The process
        // timeout is only a fallback for a bridge that does not respond.
        let limit = time_limit(collect_changes, remaining);
        let seconds = limit.as_millis().div_ceil(1000) as u64;
        spec.timeout = limit + Duration::from_secs(5);
        // Magic, status, output length + bytes, count and two NULs per file.
        spec.output_limit =
            12 + MAX_OUTPUT + snapshot::MAX_NAMES + snapshot::MAX_BYTES + 2 * snapshot::MAX_FILES;
        if broker.is_some() {
            spec.output_limit += proxy::MAX_PREFIX;
        }
        let process = start_process(
            spec,
            files,
            command,
            false,
            Some(seconds),
            input,
            &cancelled,
        )?;
        let offset = if let Some(broker) = broker {
            proxy::service(&process, &cancelled, broker)?
        } else {
            0
        };
        wait_for(&process, &cancelled)?;
        let report = process.wait()?;
        if report.outcome == Outcome::TimedOut {
            return Ok((
                Update {
                    output: "[Stopped at the time limit.]".into(),
                    status: Some(124),
                    unsupported: false,
                },
                vec![],
            ));
        }
        if report.outcome != Outcome::Exited(0) || report.total != report.output.len() as u64 {
            return Err(unavailable());
        }
        let result = decode(&report.output[offset..])?;
        check(&cancelled)?;
        if !collect_changes && !result.1.is_empty() {
            return Err(unavailable());
        }
        Ok(result)
    }
}

pub(super) fn decode(wire: &[u8]) -> io::Result<(Update, Files)> {
    let wire = wire.strip_prefix(b"IW1").ok_or_else(unavailable)?;
    let (&code, wire) = wire.split_first().ok_or_else(unavailable)?;
    let (&length, wire) = wire.split_first_chunk::<4>().ok_or_else(unavailable)?;
    let (raw, wire) = wire
        .split_at_checked(u32::from_le_bytes(length) as usize)
        .ok_or_else(unavailable)?;
    let (&count, wire) = wire.split_first_chunk::<4>().ok_or_else(unavailable)?;
    let count = u32::from_le_bytes(count);
    let mut unsupported = count == UNSUPPORTED;
    let count = if unsupported { 0 } else { count as usize };
    if count > snapshot::MAX_FILES || raw.len() > MAX_OUTPUT {
        return Err(unavailable());
    }
    let mut output = String::from_utf8_lossy(raw).into_owned();
    let limit = MAX_OUTPUT - TRUNCATED.len();
    if output.len() > limit {
        output.truncate(output.floor_char_boundary(limit));
        output.push_str(TRUNCATED);
    }
    let mut fields = std::str::from_utf8(wire)
        .map_err(|_| unavailable())?
        .split('\0');
    let mut changes = Files::with_capacity(count);
    for _ in 0..count {
        let path = fields.next().ok_or_else(unavailable)?;
        let text = fields.next().ok_or_else(unavailable)?;
        changes.push((path.into(), text.into()));
    }
    if fields.next() != Some("") || fields.next().is_some() {
        return Err(unavailable());
    }
    if validate(&changes).is_err() {
        unsupported = true;
        changes.clear();
    }
    Ok((
        Update {
            output,
            status: Some(code.into()),
            unsupported,
        },
        changes,
    ))
}

pub(super) fn validate(files: &Files) -> io::Result<()> {
    snapshot::validate(files)?;
    portable_names(files)
}

pub(super) fn portable_names(files: &[(String, String)]) -> io::Result<()> {
    let mut seen = std::collections::HashSet::new();
    for (name, _) in files {
        if !seen.insert(name.to_lowercase()) || name.split('/').any(reserved) {
            return Err(unavailable());
        }
    }
    Ok(())
}

pub(super) fn reserved(part: &str) -> bool {
    let upper = part.to_uppercase();
    let stem = upper.split('.').next().unwrap_or_default().trim_end();
    matches!(upper.as_str(), ".GIT" | ".ENV")
        || upper.starts_with(".ENV.")
        || stem
            .rsplit_once('~')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        || matches!(stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
            })
        })
        || part.contains(['<', '>', '"', '|', '?', '*'])
        || part.chars().any(|c| {
            matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{206f}' | '\u{feff}')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Files {
        vec![
            ("src/a".into(), "hello\r\nthere".into()),
            ("unchanged".into(), "untouched\r\n".into()),
        ]
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "needs a live sandbox and helper"]
    fn a_check_uses_only_the_remaining_time() -> io::Result<()> {
        use std::time::Instant;
        let start = Instant::now();
        for collect in [true, false] {
            let command = "echo progress; echo new > file; sleep 30";
            let (update, files) = run_bounded(sample(), command, collect, Duration::from_secs(2))?;
            assert_eq!(update.status, Some(124));
            assert!(update.output.starts_with("progress\n"), "{update:?}");
            assert!(update.output.contains("time limit of 2 seconds"));
            assert!(files.is_empty() && !update.unsupported);
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        Ok(())
    }

    #[test]
    fn only_discarded_commands_get_time_for_a_whole_test_suite() {
        let hour = Duration::from_secs(3600);
        assert_eq!(time_limit(true, hour), Duration::from_secs(60));
        assert_eq!(time_limit(false, hour), Duration::from_secs(600));
        let left = Duration::from_millis(1500);
        assert_eq!(time_limit(false, left), left);
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn a_check_has_room_for_build_output() -> io::Result<()> {
        let command = "head -c 100000000 /dev/zero > /tmp/a && head -c 100000000 /dev/zero > b";
        assert_eq!(run_writable(vec![], command, false)?.0.status, Some(0));
        assert_ne!(run_writable(vec![], command, true)?.0.status, Some(0));
        Ok(())
    }

    #[test]
    fn changes_need_a_complete_framed_result() -> io::Result<()> {
        let wire = b"IW1\x07\x02\0\0\0ok\x01\0\0\0path\0data\0";
        let (update, changes) = decode(wire)?;
        assert_eq!(update.status, Some(7));
        assert_eq!(update.output, "ok");
        assert_eq!(changes, vec![("path".into(), "data".into())]);
        for size in 0..wire.len() {
            assert!(decode(&wire[..size]).is_err());
        }
        assert!(decode(&[wire.as_slice(), b"x"].concat()).is_err());
        for wire in [
            b"IW1\x07\x02\0\0\0ok\x01\0\0\0../bad\0data\0".as_slice(),
            b"IW1\x07\x02\0\0\0ok\xff\xff\xff\xff",
        ] {
            let (update, changes) = decode(wire)?;
            assert!(update.unsupported && changes.is_empty());
            assert_eq!((update.output.as_str(), update.status), ("ok", Some(7)));
        }
        assert!(decode(b"IW1\0\0\0\0\0\xff\xff\xff\xffpath\0data\0").is_err());
        assert!(decode(b"IW1\0\0\0\0\0\x01\0\0\0path\0\xff\0").is_err());
        Ok(())
    }

    #[test]
    fn refuses_aliases_and_reserved_components() -> io::Result<()> {
        validate(&sample())?;
        for path in [
            "dir/.GiT/config",
            "file:stream",
            ".git",
            "AUX.txt",
            "GIT~1/config",
            "nested/.env.local",
            "dir/\u{2028}x",
            "dir/\u{feff}x",
            "../x",
            "dir/\u{202e}x",
        ] {
            assert!(
                validate(&vec![(path.into(), String::new())]).is_err(),
                "{path}"
            );
        }
        assert!(validate(&vec![("a".into(), "".into()), ("A".into(), "".into())]).is_err());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn changes_come_only_from_the_private_tree() -> io::Result<()> {
        let command = r#"set -eu
test -d .git && test ! -w .git
if (echo attempt > .git/config) 2>/dev/null; then exit 4; fi
test ! -e /mnt/c && test ! -e /usr/lib/wsl
test ! -w / && test ! -w /home/user
test -z "$(ls -A /tmp)"
echo scratch > /tmp/private
printf '\nextra' >> src/a
mkdir new
printf '世界\r\n' > 'new/文件'
printf '[["forged","text"]]'
printf 'stderr' >&2
exit 7"#;
        let (update, changes) = run_writable(sample(), command, true)?;
        assert_eq!(update.output, "[[\"forged\",\"text\"]]stderr");
        assert_eq!(update.status, Some(7));
        assert_eq!(
            changes,
            vec![
                ("new/文件".into(), "世界\r\n".into()),
                ("src/a".into(), "hello\r\nthere\nextra".into()),
            ]
        );
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn writable_mounts_are_bounded_and_the_network_is_private() -> io::Result<()> {
        let command = r#"python3 -I -S -B -c '
import os, socket
for mount in ("/workspace", "/tmp"):
    info = os.statvfs(mount)
    assert 0 < info.f_frsize * info.f_blocks <= 67108864, mount
for path in ("/dev", "/dev/shm", "/home/user", "/"):
    assert not os.access(path, os.W_OK), path
assert all(name == "lo" for _, name in socket.if_nameindex())
'"#;
        let (update, changes) = run_writable(vec![], command, true)?;
        assert_eq!(update.status, Some(0), "{update:?}");
        assert!(changes.is_empty());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn checks_discard_everything_and_start_fresh() -> io::Result<()> {
        let command = r#"set -eu
rm src/a
printf '\000\377' > scratch
cp scratch /tmp/
echo done"#;
        let (update, changes) = run_writable(sample(), command, false)?;
        assert_eq!(update.status, Some(0));
        assert_eq!(update.output, "done\n");
        assert!(changes.is_empty());
        let (update, changes) = run_writable(
            sample(),
            "test ! -e /tmp/scratch && test ! -e scratch && cat src/a",
            true,
        )?;
        assert_eq!(update.output, "hello\r\nthere");
        assert!(changes.is_empty());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn unsafe_changes_reject_the_entire_batch_but_keep_the_output() -> io::Result<()> {
        for command in [
            "rm src/a",
            "mv src/a moved",
            "ln -s /etc link",
            "ln src/a hardlink",
            "mkfifo pipe",
            "touch 'x:stream'",
            "touch 'bad\nname'",
            "mkdir SRC && touch SRC/a",
            "touch .GiT",
            "printf '\\000' > file",
            "printf '\\377' > file",
            "truncate -s 33554433 large",
            r#"python3 -I -S -B -c 'for i in range(2049): open(str(i), "w").close()'"#,
        ] {
            let script = format!("echo staged > valid; {command}; echo finished; exit 5");
            let (update, changes) = run_writable(sample(), &script, true)?;
            assert!(update.unsupported && changes.is_empty(), "{script}");
            assert!(update.output.ends_with("finished\n"), "{script}");
            assert_eq!(update.status, Some(5), "{script}");
        }
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn generated_directories_are_scratch_output() -> io::Result<()> {
        let files = vec![
            ("calc.py".into(), "VALUE = 3\n".into()),
            (
                "test_calc.py".into(),
                "import calc\nassert calc.VALUE == 3\n".into(),
            ),
        ];
        let command = r#"set -eu
python3 -c 'import test_calc'
test -d __pycache__
mkdir -p target/debug node_modules/a .pytest_cache
printf '\000' > target/debug/app
ln -s /etc node_modules/a/link
echo '*' > .pytest_cache/.gitignore
echo passed | tee report"#;
        let (update, changes) = run_writable(files, command, true)?;
        assert!(!update.unsupported, "{update:?}");
        assert_eq!(
            (update.output.as_str(), update.status),
            ("passed\n", Some(0))
        );
        assert_eq!(changes, [("report".into(), "passed\n".into())]);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn full_snapshot_leaves_room_for_command_output() -> io::Result<()> {
        let files = (0..snapshot::MAX_FILES)
            .map(|i| (format!("dir{i}/sample"), i.to_string()))
            .collect();
        let (update, changes) =
            run_writable(files, "cat dir2047/sample; echo x > dir0/sample", true)?;
        assert_eq!(update.output, "2047");
        assert_eq!(update.status, Some(0));
        assert_eq!(changes, vec![("dir0/sample".into(), "x\n".into())]);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn output_truncation_does_not_truncate_the_changes() -> io::Result<()> {
        let (update, changes) =
            run_writable(sample(), "yes | head -c 300000; echo ok > report", true)?;
        assert_eq!(update.status, Some(0));
        assert!(update.output.ends_with(TRUNCATED));
        assert_eq!(update.output.len(), MAX_OUTPUT);
        assert_eq!(changes, vec![("report".into(), "ok\n".into())]);
        Ok(())
    }
}
