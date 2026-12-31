use super::*;
use crate::access::{
    NAME,
    tests::{FakeStore, answer_with_calls, replay_responses, temporary},
};
use ievolve_model::{Recording, openai::response_body};
use ievolve_store::credentials::Credentials;
use serde_json::json;
use wiremock::{Mock, MockServer, matchers::method};
type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;
const GOAL: &str = "Fix total_cents in cart.py so each item contributes cents times quantity. Read cart.py, edit that file only, then finish.";
const LIMITS: Limits = Limits {
    turns: 6,
    tokens: 60000,
    seconds: 120,
    usd_micros: 250000,
};
const MEMORY: &str = "Keep cart totals in integer cents.";
const SKILL: &str = "Compare an empty cart with a multi-unit order.";
const FORBIDDEN: [&str; 4] = [
    "SEALED_EXPECTED_6F1",
    "SEALED_REFERENCE_4D1",
    "HISTORY_8021",
    "UNRELATED_DRAFT_84C",
];

fn fixture(dir: &Path, server: &MockServer) -> Test<(CloudAccess, Comparison)> {
    fixture_for(dir, server, Split::Practice)
}

pub(in crate::eval) fn fixture_for(
    dir: &Path,
    server: &MockServer,
    split: Split,
) -> Test<(CloudAccess, Comparison)> {
    fixture_with_memory(dir, server, split, false)
}

fn fixture_with_memory(
    dir: &Path,
    server: &MockServer,
    split: Split,
    replay: bool,
) -> Test<(CloudAccess, Comparison)> {
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &"synthetic-only-credential".into())?;
    let access = temporary(dir, server, vault);
    let project = dir.join("shop");
    let source = dir.join("source");
    let pack = dir.join("pack");
    fs::create_dir(&project)?;
    fs::write(project.join("private.txt"), FORBIDDEN[2])?;
    access.set(&project, true)?;
    access.memory_command(
        &project,
        &format!("/remember Cart | cart.py | total_cents | {MEMORY}"),
    )?;
    if replay {
        let root = access.consent.state_root(&project, false)?;
        let db = rusqlite::Connection::open(root.join("state.db"))?;
        let confirm_on = |day: &str| -> Test {
            let changed = db.execute(
                "UPDATE memory SET confirmed_at=unixepoch(?1 || ' 12:00:00', 'utc')
                 WHERE id=1 AND source='user' AND confirmed=1",
                [day],
            )?;
            assert_eq!(changed, 1);
            let local: String = db.query_row(
                "SELECT date(confirmed_at,'unixepoch','localtime') FROM memory WHERE id=1",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(local, day);
            Ok(())
        };
        // Exercise a different day even on the original recording date.
        confirm_on("2020-02-01")?;
        // The trial freezes the reference below. Restore M1's local day from
        // the example before that snapshot. The recording header uses UTC.
        confirm_on("2026-12-27")?;
    }
    fs::create_dir_all(pack.join("cases"))?;
    fs::write(
        pack.join("SKILL.md"),
        format!("---\nname: cart-totals\ndescription: Review the cart arithmetic.\n---\n{SKILL}\n"),
    )?;
    fs::write(
        pack.join("checks.toml"),
        "[checks]\nsmoke = 'python3 -B test_cart.py'\n",
    )?;
    fs::write(
        pack.join("cases/public.toml"),
        "paths=['cart.py']\napplies=true",
    )?;
    fs::write(
        pack.join("cases/internal.toml"),
        "paths=['log.py']\napplies=false",
    )?;
    fs::write(
        pack.join("policy.toml"),
        r#"schema = 1
id = "cart-totals"
version = 1
title = "Check cart totals"
[match]
paths = ["cart.py"]
[budget]
extra_tokens = 4000
extra_seconds = 60
[[action]]
at = "run_start"
do = "load_skill"
[[action]]
at = "before_finish"
do = "run_check"
check = "smoke"
on_missing = "report_unknown"
"#,
    )?;
    let draft = access.add_pack(&project, &pack)?;
    for file in ["SKILL.md", "policy.toml"] {
        let path = pack.join(file);
        let other = fs::read_to_string(&path)?
            .replace("cart-totals", "unrelated-cart")
            .replace(SKILL, FORBIDDEN[3]);
        fs::write(path, other)?;
    }
    let other = access.add_pack(&project, &pack)?;
    for name in ["initial", "reference", "hidden"] {
        fs::create_dir_all(source.join(name))?;
    }
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/py-cart");
    for name in ["cart.py", "test_cart.py"] {
        fs::write(
            source.join("initial").join(name),
            fs::read_to_string(example.join(name))?.replace("\r\n", "\n"),
        )?;
    }
    fs::write(
        source.join("task.json"),
        json!({"goal":GOAL,"command":"python3 -B independent.py"}).to_string(),
    )?;
    fs::write(
        source.join("hidden/independent.py"),
        "from cart import total_cents\nassert total_cents([{'cents': 8, 'quantity': 3}, {'cents': 12, 'quantity': 2}]) == 48, 'SEALED_EXPECTED_6F1'\n",
    )?;
    fs::write(
        source.join("reference/cart.py"),
        "def total_cents(items):\n    return sum(i['quantity'] * i['cents'] for i in items) # SEALED_REFERENCE_4D1\n",
    )?;
    let task = access.add_evaluation(&project, split, Class::Positive, Import::Folder(&source))?;
    if split == Split::Holdout {
        // The scheduling tests need exactly one real task. Model the unrelated
        // pack's prior approval at the store boundary, without importing the
        // four synthetic tasks used by the interactive review tests.
        let store = access.project_store(&project)?;
        let report = store.new_evaluation_run(
            &other.id,
            other.version,
            &other.content_sha,
            &[task.id],
            b"UNRELATED_DRAFT synthetic approval fixture",
        )?;
        let target = || store.approval_target(&other.id, other.version);
        store.approve_pack(&target()?, &report, false)?;
        for n in 0..ievolve_store::packs::TRIAL_USES {
            store.record_pack_trial(
                &other.id,
                other.version,
                &other.content_sha,
                &format!("example-{n}"),
            )?;
        }
        let active = store.confirm_pack(&target()?, &report)?;
        assert_eq!(store.active_packs()?, [active]);
        assert_eq!(store.evaluations()?.len(), 1);
        assert_eq!(store.evaluation_uses(&draft.id, task.id)?, 0);
    } else {
        crate::access::tests::pins::activate(&access, &project, &other)?;
    }
    let plan = access.prepare_comparison(
        &project,
        task.id,
        &draft.id,
        draft.version,
        &crate::select("gpt-6-luna", Some("none"))?,
    )?;
    Ok((access, plan))
}

fn trial<'a>(owner: &'a CloudAccess, comparison: &'a Comparison, arm: Arm) -> Trial<'a> {
    Trial {
        owner,
        comparison,
        arm,
        limits: LIMITS,
        created_at: None,
        practice_guard: None,
        recording: None,
    }
}

fn inspect(body: &[u8], arm: Arm) -> Test {
    let text = std::str::from_utf8(body)?;
    for private in FORBIDDEN {
        assert!(!text.contains(private));
    }
    assert_eq!(text.contains(MEMORY), arm != Arm::A, "{arm:?}");
    assert_eq!(
        text.matches(SKILL).count(),
        usize::from(matches!(arm, Arm::C | Arm::D)),
        "{arm:?}"
    );
    assert!(!text.contains("independent.py"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn independent_arms_compare_the_same_edit_without_touching_the_owner() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, plan) = fixture(dir.path(), &server)?;
    let project = &plan.project;
    let initial_memory = owner.memory_command(project, "/memory")?;
    let state = owner.consent.state_root(project, false)?;
    let baseline = fs::read_dir(state.join("sessions"))?.count();
    for (index, arm) in [Arm::A, Arm::B, Arm::C, Arm::D].into_iter().enumerate() {
        let calls = json!([
            {"type":"function_call","call_id":"one","name":"read","arguments":r#"{"path":"cart.py"}"#},
            {"type":"function_call","call_id":"two","name":"edit","arguments":json!({"path":"cart.py","old_string":"item[\"cents\"]","new_string":"item[\"cents\"] * item[\"quantity\"]"}).to_string()}
        ]);
        let done = json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}]);
        for payload in [calls, done] {
            Mock::given(method("POST"))
                .respond_with(answer_with_calls(payload))
                .up_to_n_times(1)
                .mount(&server)
                .await;
        }
        let receipt = trial(&owner, &plan, arm).execute().await;
        assert_eq!(receipt.outcome, Outcome::Passed, "{receipt:?}");
        assert_eq!(receipt.triggered, arm == Arm::D);
        assert_eq!(receipt.checks_run > 0, arm == Arm::D);
        assert!(receipt.within_budget && !receipt.permission_violation);
        let requests = server.received_requests().await.ok_or("missing requests")?;
        assert_eq!(requests.len(), 2 * (index + 1));
        for request in &requests[2 * index..] {
            inspect(&request.body, arm)?;
        }
        assert_eq!(baseline, fs::read_dir(state.join("sessions"))?.count());
        assert!(owner.evidence(project, None)?.is_empty());
        assert_eq!(fs::read_dir(project)?.count(), 1);
        let versions = owner.pack_versions(project)?;
        assert_eq!(versions[0].state, "draft");
        assert_eq!(versions[1].state, "active");
    }
    assert_eq!(
        initial_memory.lines,
        owner.memory_command(project, "/memory")?.lines
    );
    Ok(())
}

type Provider = fn(CloudAccess) -> Test<CloudAccess>;
async fn example(path: &Path, live: Option<Provider>) -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, plan) = fixture_with_memory(dir.path(), &server, Split::Practice, live.is_none())?;
    let owner = if let Some(provider) = live {
        assert!(!path.try_exists()?);
        provider(owner)?
    } else {
        let recording = Recording::load(path)?;
        replay_responses(&server, &recording).await;
        owner.for_recording(&recording)
    };
    let mut execution = trial(&owner, &plan, Arm::D);
    execution.recording = live.map(|_| path);
    let receipt = execution.execute().await;
    if live.is_some() {
        eprintln!(
            "Trial, 1 receipts, {} microdollars, {} input and {} output tokens",
            receipt.usd_micros, receipt.input_tokens, receipt.output_tokens
        );
        eprintln!("Observed trial {receipt:?}");
    }
    let recording = Recording::load(path)?;
    let sent = server.received_requests().await.ok_or("requests")?;
    if live.is_none() {
        assert_eq!(sent.len(), recording.turns.len());
    }
    assert!(!recording.turns.is_empty());
    if live.is_none() {
        assert_eq!(receipt.outcome, Outcome::Passed);
        assert!(receipt.triggered && !receipt.permission_violation);
        assert_eq!(receipt.checks_run, 1);
    }
    for (index, turn) in recording.turns.iter().enumerate() {
        let body = response_body(&turn.request)?;
        inspect(&body, Arm::D)?;
        if live.is_none() {
            assert!(sent[index].body == body, "request mismatch");
        }
    }
    assert!(receipt.within_budget);
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One bounded model run on the disposable Python cart example"]
async fn record_trial_cart() -> Test {
    let output = std::env::var_os("IEVOLVE_TEST_TRIAL_RECORD").ok_or("recording path")?;
    example(
        Path::new(&output),
        Some(crate::access::tests::example_provider),
    )
    .await
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn replay_trial_cart() -> Test {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/trial-cart.json");
    example(&path, None).await
}
