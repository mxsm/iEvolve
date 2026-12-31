use std::{fs, io};

use ievolve_authz::{Decision, Layer, Policy};
use ievolve_core::Effect;
use proptest::{prelude::*, test_runner::TestRunner};

use Decision::{Allow, Ask, Deny};
use Effect::{Connect, Execute, Read, Unknown, Write};

type Settings = (Decision, Vec<(Effect, Decision)>);

fn layer((default, rules): &Settings) -> Layer {
    rules
        .iter()
        .fold(Layer::new(*default), |layer, (rule, decision)| {
            layer.with(rule.clone(), *decision)
        })
}

// Each group's first effect is the request and the rest are its matching
// ancestors. This oracle does not use the policy's path or rule matcher.
fn expected((default, rules): &Settings, matching: &[Effect]) -> Decision {
    rules
        .iter()
        .filter(|(effect, _)| matching.contains(effect))
        .map(|(_, decision)| *decision)
        .max()
        .unwrap_or(*default)
}

fn command() -> Effect {
    Execute {
        program: "check".into(),
        args: vec!["--release".into()],
    }
}

#[test]
fn each_layer_can_independently_set_the_limit() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    assert!(Allow < Ask && Ask < Deny);
    let write = Write("deploy/output".into());
    for limit in [Allow, Ask, Deny] {
        for index in 0..3 {
            let mut layers = [Allow; 3].map(Layer::new);
            layers[index] = Layer::new(Deny).with(Write("deploy".into()), limit);
            let [user, project, run] = layers;
            let policy = Policy::new(root.path(), user, project, run)?;
            assert_eq!(
                policy.evaluate(std::slice::from_ref(&write)).decision,
                limit
            );
        }
    }
    Ok(())
}

#[test]
fn random_layer_intersections_never_widen_any_grant() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir_all(root.path().join("deploy/sub"))?;
    let writes = vec![
        Write("deploy/sub/file".into()),
        Write("deploy/sub".into()),
        Write("deploy".into()),
    ];
    let reads = vec![Read("deploy/sub/file".into()), Read("deploy".into())];
    let network = vec![Connect {
        host: "example.test".into(),
        port: 443,
    }];
    let execute = vec![command()];
    let groups = [&writes, &reads, &network, &execute];
    let mut effects = groups
        .iter()
        .flat_map(|group| group.iter().cloned())
        .collect::<Vec<_>>();
    effects.push(Unknown);
    let choice = || prop_oneof![Just(Allow), Just(Ask), Just(Deny)];
    let rules = prop::collection::vec((prop::sample::select(effects), choice()), 0..12);
    let settings = prop::array::uniform3((choice(), rules));
    let mut runner = TestRunner::new(ProptestConfig {
        cases: 512,
        failure_persistence: None,
        ..ProptestConfig::default()
    });
    runner
        .run(&settings, |layers| {
            let [user, project, run] = layers.each_ref().map(layer);
            let policy = Policy::new(root.path(), user, project, run)?;
            let mut combined = Allow;
            let mut request = Vec::new();
            let mut resources = Vec::new();
            for group in groups {
                let effect = &group[0];
                let result = policy.evaluate(std::slice::from_ref(effect));
                let mut intersection = Allow;
                if matches!(effect, Execute { .. }) {
                    prop_assert!(result.effects.contains(&Unknown));
                    prop_assert!(result.command_policy.is_some());
                }
                for (index, settings) in layers.iter().enumerate() {
                    let mut limit = expected(settings, group);
                    if matches!(effect, Execute { .. }) {
                        limit = limit.max(expected(settings, &[Unknown]));
                    }
                    prop_assert!(
                        result.decision >= limit,
                        "layer {} limits {:?} to {:?}, got {:?}",
                        index,
                        effect,
                        limit,
                        result.decision
                    );
                    intersection = intersection.max(limit);
                }
                prop_assert_eq!(result.decision, intersection, "effect {:?}", effect);
                if !matches!(effect, Execute { .. }) {
                    resources.push((effect, intersection));
                }
                combined = combined.max(intersection);
                request.push(effect.clone());
            }
            let result = policy.evaluate(&request);
            prop_assert_eq!(result.decision, combined);
            let command_policy = result
                .command_policy
                .ok_or_else(|| TestCaseError::fail("missing command_policy"))?;
            for (effect, limit) in resources {
                prop_assert_eq!(
                    command_policy.permits(effect),
                    limit == Allow,
                    "command_policy {:?}",
                    effect
                );
            }
            Ok(())
        })
        .map_err(io::Error::other)
}

#[test]
fn refusals_apply_to_effects_across_tools_without_blocking_siblings() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir_all(root.path().join("deploy/sub"))?;
    let mut policy = Policy::new(
        root.path(),
        Layer::new(Allow),
        Layer::new(Allow),
        Layer::new(Allow),
    )?;
    let write = Write("deploy/sub/file".into());
    let read = Read("deploy/sub/file".into());
    let calls = [
        ("write", vec![write.clone()]),
        ("edit", vec![read.clone(), write.clone()]),
        ("shell", vec![command(), write]),
    ];
    for (name, effects) in &calls {
        assert_eq!(policy.evaluate(effects).decision, Allow, "{name}");
    }
    policy.refuse(Write("deploy".into()))?;
    for (name, effects) in &calls {
        assert_eq!(policy.evaluate(effects).decision, Deny, "{name}");
    }
    assert_eq!(
        policy
            .evaluate(&[read, Write("deploy-old".into())])
            .decision,
        Allow
    );
    Ok(())
}
