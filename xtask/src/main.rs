mod live;

use std::{collections::BTreeSet, env, error::Error, process::Command};

use serde::Deserialize;

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "check-deps" => {}
        [cmd, rest @ ..] if cmd == "live" => return live::run(rest),
        _ => {
            return Err(
                "usage: cargo xtask check-deps | live --max-usd <amount> [--record <path>]".into(),
            );
        }
    }

    // --no-deps lists workspace members and their declared dependencies,
    // including inactive targets and optional features. Cargo reports the
    // original package name even when a dependency is renamed.
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--offline", "--format-version=1"])
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let metadata: Metadata = serde_json::from_slice(&output.stdout)?;
    let members: BTreeSet<_> = metadata.packages.iter().map(|p| &p.name).collect();
    let mut violations = BTreeSet::new();
    for package in &metadata.packages {
        for dep in &package.dependencies {
            if members.contains(&dep.name)
                && !allowed(
                    short_name(&package.name),
                    short_name(&dep.name),
                    dep.kind.as_deref() == Some("dev"),
                )
            {
                violations.insert(format!("{} -> {}", package.name, dep.name));
            }
        }
    }
    if !violations.is_empty() {
        for edge in violations {
            eprintln!("forbidden workspace dependency: {edge}");
        }
        return Err("workspace dependency check failed".into());
    }
    Ok(())
}

fn short_name(name: &str) -> &str {
    name.strip_prefix("ievolve-").unwrap_or(name)
}

fn allowed(from: &str, to: &str, dev: bool) -> bool {
    if from == "policy" {
        return matches!(to, "core" | "skills");
    }
    if dev && to == "testkit" {
        return !matches!(from, "core" | "xtask" | "testkit");
    }

    match from {
        "authz" | "executors" | "kernel" | "mcp" | "model" | "netproxy" | "process" | "skills"
        | "store" | "testkit" | "tools" => to == "core",
        "commands" => matches!(to, "core" | "process" | "netproxy"),
        "workspace" => matches!(to, "core" | "process"),
        "supervisor" => matches!(to, "core" | "authz" | "store" | "workspace"),
        "evolve" => to == "store",
        "runtime" => matches!(
            to,
            "core"
                | "evolve"
                | "executors"
                | "kernel"
                | "mcp"
                | "model"
                | "skills"
                | "tools"
                | "process"
                | "netproxy"
                | "policy"
                | "commands"
                | "store"
                | "authz"
                | "workspace"
                | "supervisor"
        ),
        "app" | "tui" => matches!(to, "core" | "runtime"),
        "cli" => matches!(to, "core" | "runtime" | "tui"),
        // core, xtask and new crates have no implicit workspace dependencies.
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_runtime_assembles_the_queue() {
        for dev in [false, true] {
            assert!(allowed("runtime", "evolve", dev));
            assert!(allowed("evolve", "store", dev));
            for name in ["kernel", "cli", "tui", "app", "store", "model", "authz"] {
                assert!(!allowed(name, "evolve", dev));
            }
            for name in ["model", "runtime", "authz", "commands", "process"] {
                assert!(!allowed("evolve", name, dev));
            }
        }
    }

    #[test]
    fn policy_cannot_reach_authorization_or_execution() {
        for dev in [false, true] {
            for target in ["core", "skills"] {
                assert!(allowed("policy", target, dev));
            }
            for forbidden in [
                "authz", "runtime", "kernel", "store", "process", "commands", "testkit",
            ] {
                assert!(!allowed("policy", forbidden, dev));
            }
            assert!(allowed("runtime", "policy", dev));
            assert!(!allowed("core", "policy", dev));
        }
    }

    #[test]
    fn testkit_is_for_tests_only() {
        assert!(allowed("kernel", "testkit", true));
        assert!(!allowed("kernel", "testkit", false));
        assert!(!allowed("core", "testkit", true));
        assert!(!allowed("xtask", "testkit", true));
    }

    #[test]
    fn boundaries_also_apply_to_dev_dependencies() {
        for dev in [false, true] {
            assert!(!allowed("core", "runtime", dev));
            for client in ["kernel", "tools", "model"] {
                assert!(allowed(client, "core", dev));
                assert!(!allowed(client, "store", dev));
            }
            for ui in ["app", "tui", "cli"] {
                assert!(allowed(ui, "runtime", dev));
                assert!(!allowed(ui, "kernel", dev));
            }
            assert!(allowed("cli", "tui", dev));
            assert!(!allowed("app", "tui", dev));
            assert!(!allowed("runtime", "cli", dev));
        }
    }
}
