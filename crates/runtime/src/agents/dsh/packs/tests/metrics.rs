use super::*;

const ID: &str = "cart-review";
const OTHER: &str = "Review other.js";

// Exercise host collection, including the real receipt boundary, without a worker.
fn collect(
    access: &CloudAccess,
    root: &Path,
    agent: &str,
    goal: &str,
    stop: &str,
    changes: Files,
    deadline: Instant,
) -> Test<usize> {
    let before = access.pack_uses(root, ID)?.len();
    let mut packs = Packs::open(access, root, goal, agent, agent == "codex")?;
    let mut brief = Brief::prepare(access, root, goal, &[], Audience::Local)?;
    let original = brief.prompt.len();
    packs.prepare(&mut brief, &mut json!({}))?;
    let extra = brief.prompt.len() - original;
    let files = review::snapshot(root)?;
    let mut fake = packs.events.first().ok_or("host match")?.clone();
    fake.result = "apply".into();
    let mut trace = vec![json!({"host_pack":fake})];
    fake.action = "run_check compat".into();
    fake.result = "failed".into();
    trace.push(json!({"host_pack":fake}));
    let attempt = Attempt {
        trace,
        stop: stop.into(),
        status: ievolve_commands::Update {
            status: Some(0),
            unsupported: false,
            output: String::new(),
        },
        changes,
    };
    let checks = || review::Checks {
        required: &[],
        tools: &[],
        deadline,
    };
    let mut proposal =
        access.evaluate_agent(root, files.clone(), attempt, Usage::default(), checks())?;
    packs.finish(
        access,
        &mut proposal,
        &files,
        &checks(),
        &mut User::default(),
    )?;
    packs.record_trials(access, &proposal)?;
    assert_eq!(access.pack_uses(root, ID)?.len(), before);
    let proposal = proposal.receipt(access, agent)?;
    packs.record_trials(access, &proposal)?;
    packs.record_trials(access, &proposal)?;
    assert_eq!(access.pack_uses(root, ID)?.len(), before + 1);
    Ok(extra)
}

#[test]
fn only_host_observations_and_completed_diffs_decide_external_misfires() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let version = sample(dir.path(), &access, &root, CHECK)?;
    activate(&access, &root, &version)?;
    let other = vec![("other.js".into(), "other".into())];
    let original = vec![("cart.js".into(), fs::read_to_string(root.join("cart.js"))?)];
    let changed = vec![("cart.js".into(), "// private change".into())];
    for (agent, goal, stop, changes, triggered, skips, unchanged) in [
        ("dsh", OTHER, "end_turn", vec![], false, 2, None),
        ("codex", GOAL, "end_turn", other, true, 1, Some(true)),
        ("pi", GOAL, "end_turn", original, true, 0, Some(true)),
        (
            "dsh",
            GOAL,
            "end_turn",
            changed.clone(),
            true,
            0,
            Some(false),
        ),
        ("codex", OTHER, "end_turn", changed, true, 1, Some(false)),
        ("pi", GOAL, "interrupted", vec![], true, 1, None),
    ] {
        // The expired check budget prevents a command launch, independently
        // of whether the host received a complete set of changed files.
        let extra = collect(&access, &root, agent, goal, stop, changes, Instant::now())?;
        assert_eq!(extra > 0, goal == GOAL);
        let history = access.pack_uses(&root, ID)?;
        let record = history.first().ok_or("external observation")?;
        let measured = &record.measured;
        assert_eq!(measured.triggered, triggered);
        assert_eq!(measured.skips, skips);
        assert_eq!(measured.findings, 0);
        assert_eq!(measured.extra_tokens, 0);
        assert_eq!(measured.estimated_tokens, extra as u64);
        assert_eq!(measured.unchanged, unchanged);
        assert!(!record.wrong);
        assert_eq!(record.misfire(), unchanged == Some(true));
        let data = serde_json::to_string(record)?;
        for private in [
            GOAL,
            CHECK,
            "cart.js",
            "other.js",
            "private change",
            "integer cents",
            "Cite the cart",
        ] {
            assert!(!data.contains(private));
        }
    }
    Ok(())
}

#[test]
fn two_matching_packs_share_the_cost_of_the_brief_once() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let first = sample(dir.path(), &access, &root, CHECK)?;
    activate(&access, &root, &first)?;
    let folder = dir.path().join(ID);
    let second = "cart-guide";
    for name in ["policy.toml", "SKILL.md"] {
        let path = folder.join(name);
        let text = fs::read_to_string(&path)?.replace(ID, second).replace(
            "do = \"load_skill\"",
            "do = \"inject_guidance\"\ntext = \"Check totals in €.\"",
        );
        fs::write(path, text)?;
    }
    let added = access.add_pack(&root, &folder)?;
    activate(&access, &root, &added)?;
    let extra = collect(
        &access,
        &root,
        "codex",
        GOAL,
        "end_turn",
        vec![],
        Instant::now(),
    )?;
    let mut sum = 0;
    for id in [ID, second] {
        let uses = access.pack_uses(&root, id)?;
        let tokens = uses.first().ok_or("pack use")?.measured.estimated_tokens;
        assert!(tokens > 0);
        sum += tokens;
    }
    assert_eq!(sum, extra as u64);
    Ok(())
}

#[test]
#[ignore = "requires the local process helper and local runner"]
fn failed_host_check_records_one_finding_and_elapsed_time() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("cart");
    let access = isolated(dir.path())?;
    let version = sample(dir.path(), &access, &root, "exit 1")?;
    crate::access::tests::pins::canary(&access, &root, &version)?;
    collect(
        &access,
        &root,
        "dsh",
        GOAL,
        "end_turn",
        vec![],
        Instant::now() + Duration::from_secs(30),
    )?;
    let history = access.pack_uses(&root, ID)?;
    let measured = &history.first().ok_or("check observation")?.measured;
    assert_eq!(measured.findings, 1);
    assert!(measured.extra_ms > 0);
    Ok(())
}
