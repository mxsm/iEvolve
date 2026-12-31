use super::*;
mod metrics;
mod record;
use super::super::tests::isolated;
use crate::access::tests::pins::activate;
use std::fs;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;
const GOAL: &str = "Read cart.js and report the exported function.";
const CHECK: &str = "touch scratch; grep -q totalCents cart.js";

fn sample(
    dir: &Path,
    access: &CloudAccess,
    root: &Path,
    command: &str,
) -> Test<crate::pack::Version> {
    let cart = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-cart/cart.js");
    fs::create_dir_all(root)?;
    fs::write(
        root.join("cart.js"),
        fs::read_to_string(cart)?.replace("\r\n", "\n"),
    )?;
    let folder = dir.join("cart-review");
    fs::create_dir_all(folder.join("cases"))?;
    fs::write(
        folder.join("SKILL.md"),
        "---\nname: cart-review\ndescription: Review the cart.\n---\nAmounts are integer cents.",
    )?;
    fs::write(
        folder.join("cases/public.toml"),
        "paths = ['cart.js']\napplies = true",
    )?;
    fs::write(
        folder.join("cases/internal.toml"),
        "paths = ['other.js']\napplies = false",
    )?;
    fs::write(
        folder.join("checks.toml"),
        format!("[checks]\ncompat = {command:?}"),
    )?;
    fs::write(
        folder.join("policy.toml"),
        r#"schema = 1
id = "cart-review"
version = 1
title = "Review amounts"
[match]
paths = ["cart.js"]
[budget]
extra_tokens = 4000
extra_seconds = 30
[[action]]
at = "run_start"
do = "load_skill"
[[action]]
at = "before_first_write"
do = "require_evidence"
key = "amount"
prompt = "Cite the cart function declaration."
[[action]]
at = "before_finish"
do = "run_check"
check = "compat"
on_missing = "report_unknown"
[[action]]
at = "on_failure"
do = "limit_retry"
max = 1
"#,
    )?;
    Ok(access.add_pack(root, &folder)?)
}

#[derive(Default)]
struct User(Vec<Value>);
impl Controller for User {
    fn approve(&mut self, _: &Value) -> bool {
        false
    }
    fn cancelled(&self) -> bool {
        false
    }
    fn progress(&mut self, value: &Value) {
        self.0.push(value.clone())
    }
}

#[test]
fn pack_trial_counts_external_receipts_once_and_never_counts_previews_or_skips() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let version = sample(dir.path(), &access, &root, CHECK)?;
    crate::access::tests::pins::canary(&access, &root, &version)?;
    let previous = Packs::open(&access, &root, GOAL, "dsh", false)?;
    assert!(previous.current(&access, &root));
    assert!(!previous.pins.is_empty());
    assert!(
        Packs::selected(
            &access,
            &root,
            GOAL,
            "dsh",
            false,
            Some(&Default::default())
        )?
        .pins
        .is_empty()
    );
    crate::access::tests::pins::canary(&access, &root, &version)?;
    assert!(!previous.current(&access, &root));
    let uses = || -> Test<u32> {
        Ok(access
            .project_store(&root)?
            .approval_target(&version.id, version.version)?
            .uses)
    };
    for (agent, goal, expected) in [
        ("dsh", "Review other.js", 0),
        ("dsh", GOAL, 1),
        ("codex", GOAL, 2),
        ("pi", GOAL, 3),
    ] {
        let before = uses()?;
        let packs = Packs::open(&access, &root, goal, agent, false)?;
        let attempt = Attempt {
            trace: vec![],
            stop: "end_turn".into(),
            status: ievolve_commands::Update {
                status: Some(0),
                unsupported: false,
                output: String::new(),
            },
            changes: if goal == GOAL {
                vec![("cart.js".into(), "export const totalCents = 0;".into())]
            } else {
                vec![]
            },
        };
        let mut proposal = access.evaluate_agent(
            &root,
            review::snapshot(&root)?,
            attempt,
            Usage::default(),
            review::Checks {
                required: &[],
                tools: &[],
                deadline: Instant::now() + Duration::from_secs(30),
            },
        )?;
        // Two host decisions in one task still represent one use.
        proposal.pack_events.clone_from(&packs.events);
        proposal.pack_events.extend_from_within(..);
        packs.record_trials(&access, &proposal)?;
        assert_eq!(uses()?, before);
        let proposal = proposal.receipt(&access, agent)?;
        packs.record_trials(&access, &proposal)?;
        packs.record_trials(&access, &proposal)?;
        assert_eq!(uses()?, expected);
    }
    Ok(())
}

#[test]
fn all_adapters_share_the_same_approved_brief_and_keep_host_data_private() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let version = sample(dir.path(), &access, &root, CHECK)?;
    for approved in [false, true] {
        if approved {
            activate(&access, &root, &version)?;
        }
        for (agent, mcp) in [
            ("dsh", false),
            ("dsh", true),
            ("codex", false),
            ("codex", true),
            ("pi", false),
        ] {
            let mut packs = Packs::open(&access, &root, GOAL, agent, mcp)?;
            let mut brief = Brief::prepare(&access, &root, GOAL, &[], Audience::Local)?;
            let mut launch = json!({});
            packs.prepare(&mut brief, &mut launch)?;
            if !approved {
                assert_eq!(brief.prompt, GOAL);
                assert_eq!(launch, json!({}));
                assert!(packs.events.is_empty());
                continue;
            }
            assert!(brief.prompt.contains("Amounts are integer cents."));
            assert!(brief.prompt.contains("Cite the cart function declaration."));
            assert_eq!(brief.prompt.contains("task MCP"), mcp);
            assert_eq!(brief.prompt.contains("final reply"), !mcp);
            for private in [
                "policy.toml",
                CHECK,
                "approved",
                "active_version",
                &version.content_sha,
            ] {
                assert!(!brief.prompt.contains(private));
            }
            assert!(launch.to_string().contains(CHECK));
            assert!(
                packs
                    .events
                    .iter()
                    .all(|e| e.effect_claim == "unproven" && e.content_sha == version.content_sha)
            );
            assert!(
                packs
                    .events
                    .iter()
                    .any(|e| e.action == "match" && e.result == "apply")
            );
            let files = vec![
                ("cart.js".into(), "text".into()),
                ("pack/policy.toml".into(), "rules".into()),
                ("pack/checks.toml".into(), CHECK.into()),
            ];
            assert_eq!(packs.visible(files).len(), 1);
        }
    }
    Ok(())
}

#[test]
fn a_matching_rule_interrupts_only_two_observable_identical_failures() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let draft = sample(dir.path(), &access, &root, CHECK)?;
    activate(&access, &root, &draft)?;
    for agent in ["codex", "dsh", "pi"] {
        let mut brief = Brief::prepare(&access, &root, GOAL, &[], Audience::Local)?;
        let mut packs = Packs::open(&access, &root, GOAL, agent, false)?;
        packs.prepare(&mut brief, &mut json!({}))?;
        for (id, path) in [("a", "one"), ("b", "two"), ("c", "one")] {
            assert!(!packs.stopped);
            packs.progress(
                &json!({"sessionUpdate":"tool_call","toolCallId":id,"title":"read",
                "status":"in_progress","kind":"other","rawInput":{"file_path":path}}),
            );
            packs.progress(&json!({"sessionUpdate":"tool_call_update","toolCallId":id,
                "status":"failed","content":[{"type":"content","content":{"type":"text","text":"missing"}}]}));
            packs.original(&json!(id), &json!({"path":path}), false);
        }
        assert_eq!(packs.stopped, agent != "pi");
    }
    Ok(())
}

#[test]
#[ignore = "requires the local process helper and local runner"]
fn independent_checks_cannot_supply_missing_quotes_or_publish_their_writes() -> Test {
    for (agent, mcp) in [("dsh", true), ("codex", true), ("pi", false)] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("cart");
        let access = isolated(dir.path())?;
        let draft = sample(dir.path(), &access, &root, CHECK)?;
        activate(&access, &root, &draft)?;
        let mut brief = Brief::prepare(&access, &root, GOAL, &[], Audience::Local)?;
        let mut packs = Packs::open(&access, &root, GOAL, agent, mcp)?;
        packs.prepare(&mut brief, &mut json!({}))?;
        let files = review::snapshot(&root)?;
        let required = [Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "host".into(),
            command: "test ! -f scratch".into(),
        }];
        let deadline = Instant::now() + Duration::from_secs(30);
        let checks = || review::Checks {
            required: &required,
            tools: &[],
            deadline,
        };
        let attempt = Attempt {
            trace: vec![],
            stop: "end_turn".into(),
            status: ievolve_commands::Update {
                status: Some(0),
                unsupported: false,
                output: String::new(),
            },
            changes: vec![("cart.js".into(), files[0].1.clone())],
        };
        let mut proposal =
            access.evaluate_agent(&root, files.clone(), attempt, Usage::default(), checks())?;
        assert_eq!(proposal.verdict(), Verdict::Passed);
        let mut user = User::default();
        packs.finish(&access, &mut proposal, &files, &checks(), &mut user)?;
        assert_eq!(proposal.verdict(), Verdict::NotVerified);
        assert_eq!(proposal.results.len(), 1);
        assert_eq!(proposal.results[0].verdict, Verdict::Passed);
        assert!(!proposal.depends_on_changed_tests());
        assert!(
            packs
                .events
                .iter()
                .any(|e| e.action == "run_check compat" && e.result == "passed")
        );
        assert!(
            packs
                .events
                .iter()
                .any(|e| e.action == "limit_retry" && e.result == "not_observable")
        );
        assert!(!proposal.attempt().trace.is_empty());
        assert!(!serde_json::to_string(&proposal.attempt().trace)?.contains(CHECK));
        assert!(!root.join("scratch").exists());
        let proposal = proposal.receipt(&access, agent)?;
        let state = access.consent.state_root(&root, false)?;
        let data = fs::read_to_string(state.join(format!("agent-{}.json", proposal.id)))?;
        let receipt: Value = serde_json::from_str(&data)?;
        assert_eq!(
            receipt["pack_events"],
            serde_json::to_value(proposal.pack_events())?
        );
        for private in [
            GOAL,
            CHECK,
            "cart.js",
            "Cite the cart function declaration.",
        ] {
            assert!(!data.contains(private));
        }
        assert!(proposal.accept(&access).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "stops a real pack check in the isolated local runner"]
fn cancelling_a_running_pack_check_withholds_publication_and_preserves_prior_evidence() -> Test {
    struct Cancel {
        before: usize,
        started: std::cell::Cell<Option<Instant>>,
    }
    impl Controller for Cancel {
        fn approve(&mut self, _: &Value) -> bool {
            false
        }
        fn progress(&mut self, _: &Value) {}
        fn cancelled(&self) -> bool {
            if review::DISPATCHES.get() == self.before {
                return false;
            }
            let start = self.started.get().unwrap_or_else(Instant::now);
            self.started.set(Some(start));
            start.elapsed() >= Duration::from_millis(600)
        }
    }
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let draft = sample(dir.path(), &access, &root, "sleep 20; touch pending")?;
    activate(&access, &root, &draft)?;
    let mut brief = Brief::prepare(&access, &root, GOAL, &[], Audience::Local)?;
    let mut packs = Packs::open(&access, &root, GOAL, "dsh", true)?;
    packs.prepare(&mut brief, &mut json!({}))?;
    let files = review::snapshot(&root)?;
    let required = [Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "ordinary".into(),
        command: "true".into(),
    }];
    let deadline = Instant::now() + Duration::from_secs(45);
    let checks = || review::Checks {
        required: &required,
        tools: &[],
        deadline,
    };
    let attempt = Attempt {
        trace: vec![],
        stop: "end_turn".into(),
        status: ievolve_commands::Update {
            status: Some(0),
            unsupported: false,
            output: String::new(),
        },
        changes: vec![("cart.js".into(), "export const totalCents = 5;".into())],
    };
    let mut proposal =
        access.evaluate_agent(&root, files.clone(), attempt, Usage::default(), checks())?;
    assert_eq!(proposal.verdict(), Verdict::Passed);
    let mut user = Cancel {
        before: review::DISPATCHES.get(),
        started: std::cell::Cell::new(None),
    };
    packs.finish(&access, &mut proposal, &files, &checks(), &mut user)?;
    assert!(user.started.get().ok_or("check not launched")?.elapsed() < Duration::from_secs(12));
    assert_eq!(review::DISPATCHES.get(), user.before + 1);
    assert!(
        proposal
            .pack_events()
            .iter()
            .any(|e| e.action == "run_check compat" && e.result == "not_verified")
    );
    assert_eq!(proposal.results[0].verdict, Verdict::Passed);
    assert_eq!(proposal.attempt().stop, "cancelled");
    assert_eq!(proposal.verdict(), Verdict::NotVerified);
    assert!(proposal.receipt(&access, "dsh")?.accept(&access).is_err());
    assert!(!root.join("pending").try_exists()?);
    assert_eq!(review::snapshot(&root)?, files);
    Ok(())
}
