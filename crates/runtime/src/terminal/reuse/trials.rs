use super::*;
use std::{fs, time::Duration};

fn fixture(base: &Path, name: &str) -> Test<Trial> {
    let root = base.join(name).join("same-name");
    fs::create_dir_all(root.join("vendor/units/src"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nunits={path='vendor/units'}\n",
    )?;
    fs::write(
        root.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"sample\"\nversion = \"0.1.0\"\ndependencies = [\"units\"]\n[[package]]\nname = \"units\"\nversion = \"0.1.0\"\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn count() -> usize { units::one() }\n",
    )?;
    fs::write(
        root.join("vendor/units/Cargo.toml"),
        "[package]\nname='units'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(root.join(DEPENDENCY), "pub fn one() -> usize { 1 }\n")?;
    let mut trial = Trial::new(&root, ConsentStore::new(base.join("state")))?;
    trial.review(true);
    Ok(trial)
}

fn value<'a>(files: &'a Text, path: &str) -> Test<&'a str> {
    files
        .iter()
        .find(|(name, _)| name == path)
        .map(|(_, data)| data.as_str())
        .ok_or_else(|| "missing file".into())
}

fn rebuilt(trial: &mut Trial) -> Test<Prepared> {
    let cold = trial.stage()?;
    assert!(!cold.hit);
    let warm = trial.stage()?;
    assert!(warm.hit);
    assert_eq!(cold.files, warm.files);
    assert_eq!(
        warm.files,
        stage(&trial.project, &trial.rules, &trial.secret)?
    );
    Ok(warm)
}

#[test]
fn only_current_inputs_can_hit_and_each_client_owns_its_copy() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut trial = fixture(tmp.path(), "first")?;
    let root = trial.project.root().to_owned();
    fs::write(root.join("notes"), "test-redaction-key")?;
    fs::create_dir(root.join("node_modules"))?;
    fs::write(root.join("node_modules/hidden"), "unapproved")?;
    fs::write(root.join(".env"), "private")?;
    let mut input = rebuilt(&mut trial)?;
    assert_eq!(value(&input.files, "notes")?, "[REDACTED]");
    assert!(
        input
            .files
            .iter()
            .all(|(p, _)| !p.contains("node_modules") && p != ".env")
    );
    input.files.clear();
    assert!(!trial.stage()?.files.is_empty());
    // A damaged entry cannot supply bytes even if its input key still matches.
    trial.entry.as_mut().ok_or("cache")?.files[0].1.clear();
    rebuilt(&mut trial)?;
    fs::write(root.join("Cargo.lock"), "different lock")?;
    rebuilt(&mut trial)?;
    fs::write(root.join(DEPENDENCY), "pub fn one() -> usize { 2 }\n")?;
    assert!(value(&rebuilt(&mut trial)?.files, DEPENDENCY)?.contains("2 }"));
    fs::write(root.join("src/lib.rs"), "pub fn count() -> usize { 0 }\n")?;
    rebuilt(&mut trial)?;
    trial.toolchain = "fixture-toolchain-2";
    rebuilt(&mut trial)?;
    trial.secret = "different-redaction-key".into();
    assert_eq!(
        value(&rebuilt(&mut trial)?.files, "notes")?,
        "test-redaction-key"
    );
    // Even a refusal on an unrelated path changes the full policy.
    trial.rules.refuse(Effect::Read("another".into()))?;
    rebuilt(&mut trial)?;
    trial.rules.refuse(Effect::Read("notes".into()))?;
    assert!(value(&rebuilt(&mut trial)?.files, "notes").is_err());
    trial.rules.refuse(Effect::Unknown)?;
    assert!(trial.stage().is_err());
    assert!(trial.entry.is_none());
    Ok(())
}

#[test]
fn a_matching_tree_in_another_project_and_a_replaced_root_never_hit() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut left = fixture(tmp.path(), "a")?;
    let mut right = fixture(tmp.path(), "b")?;
    rebuilt(&mut left)?;
    // Simulate a key collision in a path-indexed outer cache.
    right.entry = left.entry.take();
    rebuilt(&mut right)?;
    let path = right.project.root().to_owned();
    fs::rename(&path, tmp.path().join("old"))?;
    fs::rename(left.project.root(), path)?;
    assert!(right.stage().is_err());
    assert!(right.entry.is_none());
    Ok(())
}

#[test]
fn approval_policy_revision_and_tool_access_are_rechecked() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut trial = fixture(tmp.path(), "one")?;
    let root = trial.project.root().to_owned();
    rebuilt(&mut trial)?;
    trial.review(false);
    assert!(trial.entry.is_none());
    assert!(trial.stage().is_err());
    trial.review(true);
    rebuilt(&mut trial)?;
    // Round-trip the fixture's consent in an isolated, disposable store.
    trial.consent.set(&root, true)?;
    rebuilt(&mut trial)?;
    trial.consent.set(&root, false)?;
    trial.consent.set(&root, true)?;
    rebuilt(&mut trial)?;
    trial.consent.set_tool_record(
        &root,
        &ievolve_store::consent::ToolRecord::Paths(vec!["unapproved".into()]),
    )?;
    assert!(trial.stage().is_err());
    assert!(trial.entry.is_none());
    Ok(())
}

#[test]
fn an_edit_or_revocation_between_capture_and_handoff_invalidates_the_entry() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut trial = fixture(tmp.path(), "one")?;
    rebuilt(&mut trial)?;
    let result = trial.prepare(true, |trial| {
        fs::write(
            trial.project.root().join(DEPENDENCY),
            "pub fn one() -> usize { 7 }\n",
        )?;
        Ok(())
    });
    assert!(result.is_err() && trial.entry.is_none());
    assert!(value(&rebuilt(&mut trial)?.files, DEPENDENCY)?.contains("7 }"));
    let result = trial.prepare(true, |trial| {
        trial.review(false);
        trial.review(true);
        Ok(())
    });
    assert!(result.is_err() && trial.entry.is_none());
    rebuilt(&mut trial)?;
    let result = trial.prepare(true, |trial| {
        trial.consent.set(trial.project.root(), true)?;
        Ok(())
    });
    assert!(result.is_err() && trial.entry.is_none());
    rebuilt(&mut trial)?;
    fs::remove_file(trial.project.root().join(DEPENDENCY))?;
    assert_eq!(
        trial
            .stage()
            .err()
            .ok_or("missing dependency accepted")?
            .to_string(),
        "required input missing"
    );
    assert!(trial.entry.is_none());
    Ok(())
}

#[test]
fn the_2049th_file_disqualifies_the_entire_previously_valid_snapshot() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut trial = fixture(tmp.path(), "one")?;
    let root = trial.project.root().to_owned();
    for i in 5..2048 {
        fs::write(root.join(format!("file-{i}")), "x")?;
    }
    let full = rebuilt(&mut trial)?;
    assert_eq!(full.files.len(), 2048);
    fs::write(root.join("extra"), "x")?;
    assert_eq!(
        trial
            .stage()
            .err()
            .ok_or("partial snapshot accepted")?
            .to_string(),
        "files"
    );
    assert!(trial.entry.is_none());
    fs::remove_file(root.join("extra"))?;
    assert!(!trial.stage()?.hit);
    Ok(())
}

#[test]
#[ignore = "requires the native runner and process helper"]
fn even_a_warm_input_needs_a_new_isolated_check() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut trial = fixture(tmp.path(), "one")?;
    let root = trial.project.root().to_owned();
    let first = fs::read_to_string(root.join(DEPENDENCY))?;
    let commands = if cfg!(windows) {
        [
            "[IO.File]::WriteAllText('vendor/units/src/lib.rs','changed')",
            "if ([IO.File]::ReadAllText('vendor/units/src/lib.rs') -notmatch 'usize') { exit 6 }",
            "exit 7",
        ]
    } else {
        [
            "printf changed > vendor/units/src/lib.rs",
            "grep -q usize vendor/units/src/lib.rs",
            "exit 7",
        ]
    };
    for (i, command) in commands.into_iter().enumerate() {
        let input = trial.stage()?;
        assert_eq!(input.hit, i > 0);
        assert_eq!(value(&input.files, DEPENDENCY)?, first);
        let (result, copy) = ievolve_commands::ProjectCommands::new(&root, &trial.tools).run(
            input.files,
            command,
            true,
            Duration::from_secs(15),
            || false,
        )?;
        assert!(!result.unsupported);
        assert_eq!(result.status, Some(if i == 2 { 7 } else { 0 }));
        if i == 0 {
            assert_eq!(copy, [(DEPENDENCY.into(), "changed".into())], "{result:?}");
        }
        assert_eq!(fs::read_to_string(root.join(DEPENDENCY))?, first);
    }
    Ok(())
}

#[test]
#[ignore = "opt-in staging measurements"]
fn measure_staging() -> Test {
    for extra in [0, 64] {
        let tmp = tempfile::tempdir()?;
        let mut trial = fixture(tmp.path(), "one")?;
        let filler = format!("//{}\n", "x".repeat(8189));
        for n in 0..extra {
            fs::write(
                trial
                    .project
                    .root()
                    .join(format!("vendor/units/src/part{n}.rs")),
                &filler,
            )?;
        }
        let reference = stage(&trial.project, &trial.rules, &trial.secret)?;
        let mut times = [vec![], vec![], vec![]];
        for round in 0..36 {
            // Rotate independent uncached, cold and prefilled trials.
            for slot in 0..3 {
                let arm = (round + slot) % 3;
                trial.entry = None;
                if arm == 2 {
                    assert!(!trial.stage()?.hit);
                }
                let start = Instant::now();
                let input = trial.prepare(arm != 0, |_| Ok(()))?;
                let elapsed = start.elapsed();
                assert_eq!(input.files, reference);
                assert_eq!(input.hit, arm == 2);
                assert_eq!(input.cache_write, if arm == 1 { input.payload } else { 0 });
                if round == 0 {
                    println!(
                        "files={} arm={arm} scanned={} payload={} cache_write={}",
                        input.files.len(),
                        input.scanned,
                        input.payload,
                        input.cache_write
                    );
                }
                if round >= 5 {
                    times[arm].push(elapsed.as_micros());
                }
            }
        }
        for (name, mut values) in ["uncached", "cold", "warm"].into_iter().zip(times) {
            values.sort_unstable();
            println!(
                "files={} {name} p50_us={} p95_us={}",
                reference.len(),
                values[15],
                values[29]
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires a local command runner, the process helper and IEVOLVE_TEST_RUST_TOOLCHAIN"]
fn an_available_vendored_dependency_can_still_fail_a_locked_offline_build() -> Test {
    let tmp = tempfile::tempdir()?;
    let mut trial = fixture(tmp.path(), "one")?;
    let root = trial.project.root().to_owned();
    let folder = std::env::var("IEVOLVE_TEST_RUST_TOOLCHAIN")?;
    let tools = crate::ToolGrant::prepare(&[folder])?;
    trial.consent.set_tool_record(&root, &tools.record)?;
    trial.tools = tools;
    let command = if cfg!(windows) {
        "$env:RUSTC=(Get-Command rustc.exe).Source; cargo check --locked --offline --quiet; exit $LASTEXITCODE"
    } else {
        "cargo check --locked --offline --quiet 2>&1"
    };
    for status in [0, 101] {
        if status != 0 {
            fs::write(
                root.join(DEPENDENCY),
                "compile_error!(\"fixture changed\");\n",
            )?;
        }
        let warm = rebuilt(&mut trial)?;
        let (result, _) = ievolve_commands::ProjectCommands::new(&root, &trial.tools).run(
            warm.files,
            command,
            false,
            Duration::from_secs(30),
            || false,
        )?;
        assert_eq!(result.status, Some(status), "{}", result.output);
        if status != 0 {
            assert!(
                result.output.contains("fixture changed"),
                "{}",
                result.output
            );
        }
        assert!(!root.join("target").exists());
    }
    Ok(())
}
