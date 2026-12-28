use std::{
    collections::HashMap,
    env,
    error::Error,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde::{Deserialize, de::IgnoredAny};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const QUESTION: &str = "Use search to find count_lines, then use read to inspect its implementation and tests. \
    Which file defines it, what kind of lines does it count, and what number does the first assertion expect? \
    Answer only as: path | kind | number. Use the single word nonblank or all for kind.";
const USAGE: &str = "usage: cargo xtask live --max-usd <positive decimal> [--record <new path>]";

struct Options {
    limit: String,
    micros: u64,
    record: Option<PathBuf>,
}

fn micros(amount: &str) -> Option<u64> {
    let (whole, fraction) = match amount.split_once('.') {
        Some((_, "")) => return None,
        Some(pair) => pair,
        None => (amount, ""),
    };
    if whole.is_empty()
        || fraction.len() > 6
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let value = format!("{whole}{fraction:0<6}").parse::<u64>().ok()?;
    (value > 0).then_some(value)
}

impl Options {
    fn parse(args: &[OsString], ci: bool) -> Result<Self> {
        if ci {
            return Err("live tests are disabled in CI".into());
        }
        let [flag, limit, rest @ ..] = args else {
            return Err(USAGE.into());
        };
        if flag != "--max-usd" {
            return Err(USAGE.into());
        }
        let limit = limit.to_str().ok_or(USAGE)?.to_owned();
        let micros = micros(&limit).ok_or(USAGE)?;
        let record = match rest {
            [] => None,
            [option, value] if option == "--record" && !value.is_empty() => {
                let path = env::current_dir()?.join(value);
                let parent = path.parent().ok_or(USAGE)?.canonicalize()?;
                let destination = parent.join(path.file_name().ok_or(USAGE)?);
                match fs::symlink_metadata(&destination) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Some(destination),
                    Err(e) => return Err(e.into()),
                    Ok(_) => return Err("recording destination already exists".into()),
                }
            }
            _ => return Err(USAGE.into()),
        };
        Ok(Self {
            limit,
            micros,
            record,
        })
    }
}

#[derive(Deserialize)]
struct Tokens {
    input: u64,
    cached: u64,
    output: u64,
}

// Consume the CLI's public JSONL format without a dependency on a kernel crate.
// Never render untrusted text or reasoning on this terminal.
#[derive(Deserialize)]
enum Event {
    Session { id: String },
    Checkpoint(IgnoredAny),
    Discarded,
    Text(String),
    Thinking(IgnoredAny),
    Plan(IgnoredAny),
    Question(IgnoredAny),
    ApprovalRequested(IgnoredAny),
    Acceptance(IgnoredAny),
    Checked(IgnoredAny),
    Summary(IgnoredAny),
    ToolStarted { id: String, name: String },
    ToolFinished { id: String, ok: bool },
    Usage { tokens: Tokens, usd_micros: u64 },
}

fn verify(events: &[u8], limit: u64) -> Result<()> {
    let mut pending = HashMap::new();
    let (mut search, mut read) = (false, false);
    let mut answer = String::new();
    let mut requests = 0;
    let mut session = false;
    let mut total = 0_u64;
    let mut missed = false;
    for line in std::str::from_utf8(events)?.lines() {
        match serde_json::from_str(line).map_err(|_| "invalid live event")? {
            Event::Session { id } => {
                if session
                    || id.len() != 32
                    || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err("invalid live session ID".into());
                }
                session = true;
            }
            Event::Text(text) => answer.push_str(&text),
            Event::Discarded => answer.clear(),
            Event::Checked(_) | Event::Summary(_) => {
                return Err("read-only probe unexpectedly ran checks or reported changes".into());
            }
            Event::Thinking(_)
            | Event::Acceptance(_)
            | Event::Checkpoint(_)
            | Event::Plan(_)
            | Event::Question(_)
            | Event::ApprovalRequested(_) => {}
            Event::ToolStarted { id, name } => {
                answer.clear();
                if pending.insert(id, name).is_some() {
                    return Err("duplicate live tool call".into());
                }
            }
            Event::ToolFinished { id, ok } => {
                let name = pending.remove(&id).ok_or("unmatched live tool result")?;
                search |= ok && name == "search";
                read |= ok && name == "read";
            }
            Event::Usage { tokens, usd_micros } => {
                requests += 1;
                total = total.checked_add(usd_micros).ok_or("usage overflow")?;
                println!(
                    "request {requests} input={} cached={} output={} usd_micros={usd_micros}",
                    tokens.input, tokens.cached, tokens.output
                );
                if total > limit {
                    return Err("reported cost exceeded the requested limit".into());
                }
                if tokens.input == 0 || tokens.cached > tokens.input || tokens.output == 0 {
                    return Err("invalid live token usage".into());
                }
                if requests >= 2 && tokens.cached == 0 {
                    eprintln!("cache miss on request {requests}");
                    missed = true;
                }
            }
        }
    }
    println!("total USD {}.{:06}", total / 1_000_000, total % 1_000_000);
    if !session {
        return Err("missing live session ID".into());
    }
    if requests < 2 || missed {
        return Err("expected a cache hit on every request after the first".into());
    }
    if !pending.is_empty() || !search || !read {
        return Err("both search and read must succeed".into());
    }
    let fields = answer.split('|').map(|s| s.trim().trim_matches('`'));
    if !fields.eq(["src/lib.rs", "nonblank", "2"]) {
        return Err("unexpected answer about count_lines".into());
    }
    println!("Verified search and read. src/lib.rs | nonblank | 2");
    Ok(())
}

fn session(
    options: &Options,
    mut invoke: impl FnMut(&Path, &[OsString]) -> Result<Vec<u8>>,
) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir(root.join("src"))?;
    // Embed only the tracked example, never a user's working tree or build output.
    for (name, body) in [
        (
            ".gitignore",
            include_str!("../../tests/fixtures/rust-count/.gitignore"),
        ),
        (
            "Cargo.toml",
            include_str!("../../tests/fixtures/rust-count/Cargo.toml"),
        ),
        (
            "src/lib.rs",
            include_str!("../../tests/fixtures/rust-count/src/lib.rs"),
        ),
    ] {
        fs::write(root.join(name), body.replace("\r\n", "\n"))?;
    }
    let mut args = vec![
        "exec".into(),
        "--json".into(),
        "--max-usd".into(),
        options.limit.clone().into(),
    ];
    if let Some(record) = &options.record {
        args.extend(["--record".into(), record.clone().into_os_string()]);
    }
    args.push(QUESTION.into());
    let result = invoke(root, &["egress".into(), "allow".into(), "openai".into()])
        .and_then(|_| invoke(root, &args));
    // Revoke before parsing any event, including after a failed command.
    invoke(root, &["egress".into(), "revoke".into(), "openai".into()])
        .map_err(|_| "failed to revoke OpenAI access for the temporary project")?;
    verify(&result?, options.micros)?;
    if let Some(record) = &options.record {
        let metadata = fs::symlink_metadata(record)?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("missing live recording".into());
        }
    }
    Ok(())
}

fn build_cli() -> Result<PathBuf> {
    // Use the artifact path reported by Cargo, including custom target directories.
    let build = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "build",
            "--locked",
            "-p",
            "ievolve-cli",
            "--features",
            "live",
            "--bin",
            "ievolve",
            "--message-format=json-render-diagnostics",
        ])
        .stderr(Stdio::inherit())
        .output()?;
    if !build.status.success() {
        return Err("live CLI build failed".into());
    }
    for line in std::str::from_utf8(&build.stdout)?.lines() {
        let event: serde_json::Value = serde_json::from_str(line)?;
        if event["reason"] == "compiler-artifact"
            && event["target"]["name"] == "ievolve"
            && let Some(file) = event["executable"].as_str()
        {
            return Ok(PathBuf::from(file));
        }
    }
    Err("Cargo did not report an ievolve executable".into())
}

pub(super) fn run(args: &[OsString]) -> Result<()> {
    let ci = [
        "CI",
        "GITHUB_ACTIONS",
        "GITLAB_CI",
        "TF_BUILD",
        "JENKINS_URL",
        "BUILDKITE",
        "TEAMCITY_VERSION",
    ]
    .iter()
    .any(|key| env::var_os(key).is_some());
    let options = Options::parse(args, ci)?;
    let cli = build_cli()?;
    session(&options, |dir, args| {
        let mut command = Command::new(&cli);
        command.current_dir(dir).args(args);
        if args[0] == "exec" {
            let output = command
                .stdin(Stdio::null())
                .stderr(Stdio::inherit())
                .output()?;
            if !output.status.success() {
                return Err("live run failed".into());
            }
            return Ok(output.stdout);
        }
        // Inherit the terminal for the CLI's normal per-project consent prompt.
        if !command.status()?.success() {
            return Err("project permission command failed".into());
        }
        Ok(Vec::new())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUCCESS: &str = r#"{"Session":{"id":"0123456789abcdef0123456789abcdef"}}
{"Checkpoint":{"message":1}}
{"Plan":["Inspect"]}
{"Question":{"question":"Which?","options":[]}}
{"ApprovalRequested":{"request":"Approve?","effects":[]}}
{"Thinking":"look up the definition"}
{"Usage":{"tokens":{"input":1000,"cached":0,"output":10},"usd_micros":70}}
{"ToolStarted":{"id":"s","name":"search","effects":[]}}
{"ToolFinished":{"id":"s","ok":true}}
{"ToolStarted":{"id":"r","name":"read","effects":[]}}
{"ToolFinished":{"id":"r","ok":true}}
{"Text":"src/lib.rs | "}
{"Text":"nonblank | 2"}
{"Usage":{"tokens":{"input":1100,"cached":800,"output":10},"usd_micros":30}}
"#;

    fn options(usd: &str) -> Result<Options> {
        Options::parse(&["--max-usd".into(), usd.into()], false)
    }

    #[test]
    fn requires_an_explicit_positive_limit_before_build_or_consent() -> Result<()> {
        assert!(Options::parse(&[], false).is_err());
        assert!(Options::parse(&["--max-usd".into(), "1".into()], true).is_err());
        for bad in [
            "",
            "0",
            "0.000000",
            "0.0000001",
            "1.",
            "-1",
            "+1",
            ".5",
            "1e2",
            "NaN",
            " 1",
            "1.2.3",
            "18446744073709.551616",
        ] {
            assert!(options(bad).is_err(), "{bad}");
        }
        assert_eq!(options("0.000001")?.micros, 1);
        assert_eq!(options("1.25")?.micros, 1_250_000);
        assert_eq!(options("3")?.micros, 3_000_000);
        Ok(())
    }

    #[test]
    fn read_only_probe_never_runs_acceptance_commands_or_claims_a_change() -> Result<()> {
        verify(format!("{SUCCESS}{{\"Acceptance\":[]}}\n").as_bytes(), 100)?;
        for event in [
            r#"{"Checked":{"check":{"requirement":"Build","command":"./build"},"started_ms":1000,"duration_ms":30,"output":"OK","verdict":"passed"}}"#,
            r#"{"Summary":{"changed":["src/lib.rs"],"checks":[],"verdict":"not_verified"}}"#,
        ] {
            let result = verify(format!("{SUCCESS}{event}\n").as_bytes(), 100);
            assert!(result.is_err_and(|error| error.to_string().contains("read-only")));
        }
        Ok(())
    }

    #[test]
    fn validates_tool_results_final_answer_and_per_request_cost_and_cache() -> Result<()> {
        verify(SUCCESS.as_bytes(), 100)?;
        assert!(verify(SUCCESS.as_bytes(), 99).is_err());
        let (session, rest) = SUCCESS.split_once('\n').ok_or("missing session")?;
        assert!(verify(rest.as_bytes(), 100).is_err());
        assert!(verify(format!("{session}\n{SUCCESS}").as_bytes(), 100).is_err());
        for (from, to) in [
            ("0123456789abcdef0123456789abcdef", "../outside"),
            ("search", "read"),
            ("\"ok\":true", "\"ok\":false"),
            ("nonblank", "all"),
            ("\"cached\":800", "\"cached\":0"),
            ("\"cached\":800", "\"cached\":1200"),
            ("\"cached\":800,", ""),
            ("\"usd_micros\":30", "\"usd_micros\":null"),
        ] {
            assert!(
                verify(SUCCESS.replace(from, to).as_bytes(), 100).is_err(),
                "{from}"
            );
        }
        assert!(verify(b"", 100).is_err());
        assert!(verify(b"not json", 100).is_err());
        Ok(())
    }

    #[test]
    fn only_the_synthetic_fixture_is_used_and_recording_must_be_fresh() -> Result<()> {
        let dest = tempfile::tempdir()?;
        let output = dest.path().join("session.json");
        let args = [
            "--max-usd".into(),
            "0.75".into(),
            "--record".into(),
            output.clone().into_os_string(),
        ];
        let settings = Options::parse(&args, false)?;
        let mut commands = Vec::new();
        let mut project = PathBuf::new();
        session(&settings, |dir, args| {
            assert_eq!(std::fs::read_dir(dir)?.count(), 3);
            assert_eq!(std::fs::read_dir(dir.join("src"))?.count(), 1);
            for file in [".gitignore", "Cargo.toml", "src/lib.rs"] {
                assert!(!std::fs::read_to_string(dir.join(file))?.contains('\r'));
            }
            if project.as_os_str().is_empty() {
                project = dir.to_owned();
            }
            assert_eq!(project, dir);
            commands.push(args.to_vec());
            if args[0] == "exec" {
                let path = Path::new(&args[5]);
                assert!(path.is_absolute() && !path.starts_with(dir));
                std::fs::write(path, b"synthetic record")?;
                return Ok(SUCCESS.as_bytes().to_vec());
            }
            Ok(Vec::new())
        })?;
        assert!(!project.exists());
        assert_eq!(commands.len(), 3);
        assert_eq!(commands[0], ["egress", "allow", "openai"]);
        assert_eq!(
            &commands[1][..5],
            ["exec", "--json", "--max-usd", "0.75", "--record"]
        );
        assert_eq!(commands[1][6], QUESTION);
        assert_eq!(commands[2], ["egress", "revoke", "openai"]);
        assert!(Options::parse(&args, false).is_err());
        assert_eq!(std::fs::read(output)?, b"synthetic record");
        Ok(())
    }

    #[test]
    fn never_runs_without_consent_and_attempts_revocation_after_failures() -> Result<()> {
        for failure in ["allow", "run", "verify", "revoke"] {
            let mut actions = Vec::new();
            let result = session(&options("1")?, |_, args| {
                let action = if args[0] == "exec" {
                    "run"
                } else if args[1] == "allow" {
                    "allow"
                } else {
                    "revoke"
                };
                actions.push(action);
                if action == failure {
                    return Err("mock command failed".into());
                }
                if failure == "verify" {
                    return Ok(vec![]);
                }
                Ok(SUCCESS.as_bytes().to_vec())
            });
            assert!(result.is_err(), "{failure}");
            assert_eq!(actions.first(), Some(&"allow"));
            assert_eq!(actions.last(), Some(&"revoke"));
            assert_eq!(actions.contains(&"run"), failure != "allow");
        }
        Ok(())
    }
}
