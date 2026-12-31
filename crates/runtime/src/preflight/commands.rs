//! Check only fixed program names in an empty working copy. Project text is data,
//! never a probe or a dynamically generated command.
use super::{CheckInput, Files};
use crate::CloudAccess;
use ievolve_core::{Check, CheckShell};
use std::{path::Path, time::Duration};

const PROGRAMS: &[&str] = &[
    "cargo", "rustc", "rustfmt", "node", "npm", "npx", "pnpm", "yarn", "bun", "deno", "git", "go",
    "python", "python3", "pytest", "pip", "gcc", "clang", "make", "cmake", "java", "javac",
    "dotnet",
];

pub(super) fn programs(client: &CloudAccess, root: &Path) -> Option<Vec<&'static str>> {
    let grant = client.command_tools(root).ok()?;
    let commands = ievolve_commands::ProjectCommands::new(root, &grant);
    commands.check_paths().ok()?;
    #[cfg(windows)]
    let probe = format!(
        "$PSModuleAutoLoadingPreference = 'None'; foreach ($p in '{}') {{ \
         if (Get-Command -CommandType Application -Name $p -ErrorAction SilentlyContinue) \
         {{ [Console]::WriteLine($p) }} }}; [Console]::WriteLine('done'); exit 0",
        PROGRAMS.join("','")
    );
    #[cfg(not(windows))]
    let probe = format!(
        "for p in {}; do if command -v \"$p\" >/dev/null 2>&1; then printf '%s\\n' \"$p\"; fi; done; echo done",
        PROGRAMS.join(" ")
    );
    let (result, _) = commands
        .run(Vec::new(), &probe, false, Duration::from_secs(10), || false)
        .ok()?;
    if result.status != Some(0) || result.unsupported {
        return None;
    }
    // Reject unexpected output rather than relaying a path or error.
    let mut lines = result.output.lines();
    if lines.next_back() != Some("done") {
        return None;
    }
    lines
        .map(|line| PROGRAMS.iter().copied().find(|p| *p == line))
        .collect()
}

fn dependencies(tool: &str, args: &[&str], files: &Files) -> &'static str {
    let find = |path: &str| files.iter().find(|(name, _)| name == path);
    match (tool, args) {
        (_, ["--version"]) => "none",
        ("npm", ["ci", ..])
            if find("package-lock.json").is_none() && find("npm-shrinkwrap.json").is_none() =>
        {
            "missing_npm_lock"
        }
        ("cargo", ["check" | "build" | "test", ..])
            if find("Cargo.toml").is_some()
                && args.iter().any(|s| matches!(*s, "--locked" | "--frozen"))
                && !args.iter().any(|s| s.starts_with("--manifest-path"))
                && find("Cargo.lock").is_none() =>
        {
            "missing_cargo_lock"
        }
        ("npm" | "pnpm" | "yarn", ["test"] | ["run", _]) => {
            let Some((_, text)) = find("package.json") else {
                return "missing_package_json";
            };
            let Ok(manifest) = serde_json::from_str::<serde_json::Value>(text) else {
                return "invalid_package_json";
            };
            if ["dependencies", "devDependencies"].iter().any(|section| {
                manifest
                    .get(section)
                    .and_then(|s| s.as_object())
                    .is_some_and(|deps| !deps.is_empty())
            }) {
                return "node_modules_filtered";
            }
            "unknown"
        }
        ("cargo", ["check" | "build" | "test", ..])
            if !args.contains(&"--manifest-path")
                && !args.iter().any(|a| a.starts_with("--manifest-path="))
                && find("Cargo.toml").is_none() =>
        {
            "missing_cargo_toml"
        }
        _ => "unknown",
    }
}

pub(super) fn inspect(
    check: &Check,
    programs: Option<&[&str]>,
    files: Option<&Files>,
) -> CheckInput {
    let mut input = CheckInput {
        shell: check.shell.name(),
        program: None,
        availability: "unknown",
        dependencies: "unknown",
    };
    if check.shell != CheckShell::native() {
        input.availability = "shell_mismatch";
        return input;
    }
    // Never interpret shell substitutions, pipelines, compound scripts or
    // quoted arguments. Even an apparently simple script may invoke other tools.
    let command = check.command.trim();
    if !command
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b" -_./=".contains(&c))
    {
        return input;
    }
    let parts: Vec<_> = command.split_ascii_whitespace().collect();
    let Some((&first, args)) = parts.split_first() else {
        return input;
    };
    let builtin = matches!((first, args), ("exit", ["0" | "1"]))
        || (check.shell == CheckShell::PosixSh && matches!((first, args), ("true" | "false", [])));
    if builtin {
        input.program = Some("shell");
        if programs.is_some() {
            input.availability = "available";
        }
        input.dependencies = "none";
        return input;
    }
    let Some(tool) = PROGRAMS
        .iter()
        .copied()
        .find(|&p| p == first || (cfg!(windows) && first.eq_ignore_ascii_case(p)))
    else {
        return input;
    };
    input.program = Some(tool);
    if let Some(programs) = programs {
        input.availability = if programs.contains(&tool) {
            "available"
        } else {
            "missing"
        };
    }
    if let Some(files) = files {
        input.dependencies = dependencies(tool, args, files);
    }
    input
}
