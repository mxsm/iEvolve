//! Only the host may register absolute Linux installation directories.
use super::{Desktop, ExecutorChoice, ExecutorId};
use crate::CloudAccess;
use serde::Deserialize;
use std::{fs, path::Path, time::Duration};

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Installations {
    codex: Option<String>,
    pi: Option<String>,
    dsh: Option<String>,
}

fn read(access: &CloudAccess) -> Result<Installations, ()> {
    let path = access.consent.config_root().join("executors.json");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Installations::default()),
        Ok(info) if info.is_file() && info.len() <= 4096 => {}
        _ => return Err(()),
    }
    let bytes = fs::read(path).map_err(|_| ())?;
    serde_json::from_slice(&bytes).map_err(|_| ())
}

impl ExecutorId {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Dsh => "dsh",
            Self::Codex => "codex",
            Self::Pi => "pi",
            Self::All => "all",
        }
    }
    pub(super) fn saved(key: Option<&str>) -> Self {
        match key {
            Some("pi") => Self::Pi,
            Some("dsh") => Self::Dsh,
            Some("codex") => Self::Codex,
            _ => Self::Native,
        }
    }
}

pub(super) struct Programs {
    pub options: Vec<ExecutorChoice>,
    pub selected: Option<String>,
}

type State = Result<(), &'static str>;
type Probe = (String, ExecutorId, std::time::Instant, State);
#[derive(Clone, Default)]
pub(super) struct Cache(std::sync::Arc<std::sync::Mutex<Vec<Probe>>>);

impl Desktop {
    pub(super) fn programs(&self, path: &Path, selected: ExecutorId, launching: bool) -> Programs {
        // An installation path cannot supply a missing transport. Do not ask
        // for credentials or read Linux launch settings on another platform.
        let settings = if ievolve_commands::HAS_LINUX_BRIDGE {
            read(&self.access).map_err(|()| "executor_config")
        } else {
            Err("executor_platform")
        };
        let mut options = vec![ExecutorChoice {
            id: ExecutorId::Native,
            reason: None,
        }];
        let mut installation = None;
        for id in [ExecutorId::Dsh, ExecutorId::Codex, ExecutorId::Pi] {
            let candidate = settings
                .as_ref()
                .map_err(|code| *code)
                .and_then(|s| {
                    match id {
                        ExecutorId::Codex => s.codex.as_ref(),
                        ExecutorId::Pi => s.pi.as_ref(),
                        _ => s.dsh.as_ref(),
                    }
                    .ok_or("executor_missing")
                })
                .and_then(|dir| {
                    self.ready(path, id, dir, launching && selected == id)?;
                    Ok(dir.clone())
                });
            options.push(ExecutorChoice {
                id,
                reason: candidate.as_ref().err().map(|code| (*code).into()),
            });
            if id == selected {
                installation = candidate.ok();
            }
        }
        Programs {
            options,
            selected: installation,
        }
    }

    fn ready(&self, path: &Path, id: ExecutorId, dir: &str, refresh: bool) -> State {
        if id == ExecutorId::Codex {
            let allowed = self.access.consent.settings(path).is_ok_and(|s| {
                s.level != crate::Level::Local && s.openai && s.domains.contains("api.openai.com")
            });
            if !allowed {
                return Err("executor_domain");
            }
            self.access
                .credentials
                .get(crate::access::NAME)
                .map_err(|_| "credential_unavailable")?;
        }
        let mut cache = self
            .tasks
            .probes
            .0
            .lock()
            .map_err(|_| "command_unavailable")?;
        cache.retain(|(_, kind, time, _)| {
            time.elapsed() < Duration::from_secs(30) && (!refresh || *kind != id)
        });
        if let Some((_, _, _, state)) = cache.iter().find(|(p, kind, _, _)| p == dir && *kind == id)
        {
            return *state;
        }
        let state = probe(id, dir).and_then(|()| {
            if id != ExecutorId::Codex
                && !ievolve_netproxy::model::local_ready(|target| target == "127.0.0.1")
            {
                return Err("local_model_required");
            }
            Ok(())
        });
        cache.push((dir.into(), id, std::time::Instant::now(), state));
        state
    }
}

fn probe(id: ExecutorId, dir: &str) -> Result<(), &'static str> {
    if !dir.starts_with('/')
        || dir.split('/').any(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "." | ".." | ".codex" | ".claude" | ".pi"
            )
        })
    {
        return Err("executor_config");
    }
    if !ievolve_commands::HAS_LINUX_BRIDGE {
        return Err("executor_installation");
    }
    let tools = [dir.to_owned()];
    if !ievolve_commands::unusable_tools(&tools)
        .map_err(|_| "command_unavailable")?
        .is_empty()
    {
        return Err("executor_installation");
    }
    // No project files, inherited profile, program invocation or network.
    let spec = serde_json::json!([dir, id.key(), crate::agents::dsh::DSH_VERSION]);
    let (result, _) = ievolve_commands::run_cancellable(
        vec![
            (
                "probe.py".into(),
                include_str!("programs/probe.py").replace("\r\n", "\n"),
            ),
            ("spec.json".into(), spec.to_string()),
        ],
        "/usr/bin/python3 -I -S -B probe.py",
        false,
        Duration::from_secs(15),
        &tools,
        || false,
    )
    .map_err(|_| "command_unavailable")?;
    if result.status != Some(0) {
        return Err("executor_installation");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_probe_a_profile_or_relative_path() {
        for dir in [
            "/home/sample/.codex",
            "/home/sample/.pi",
            "../app",
            "/opt/../tools",
            "./codex",
        ] {
            assert_eq!(probe(ExecutorId::Dsh, dir), Err("executor_config"));
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "uses the local process helper and Python"]
    fn local_installation_check_validates_files_without_launching_node()
    -> Result<(), Box<dyn std::error::Error>> {
        let test = r##"import json, pathlib, subprocess, sys
root = pathlib.Path.cwd() / "tools"
package = root / "node_modules" / "@deepseek-ai" / "dsh"
(package / "lib").mkdir(parents=True)
(package / "lib" / "bin.js").write_text("")
(package / "package.json").write_text('{"version":"local"}')
node = root / "node"
node.write_text("#!/bin/sh\ntouch launched\n")
node.chmod(0o700)
pathlib.Path("spec.json").write_text(json.dumps([str(root), "dsh", "local"]))
def check():
    return subprocess.run([sys.executable, "-I", "-S", "-B", "probe.py"]).returncode
assert check() == 0
assert not pathlib.Path("launched").exists()
node.unlink()
node.symlink_to(sys.executable)
assert check() == 78
"##;
        let (result, _) = ievolve_commands::run_cancellable(
            vec![
                (
                    "probe.py".into(),
                    include_str!("programs/probe.py").replace("\r\n", "\n"),
                ),
                ("test.py".into(), test.into()),
            ],
            "/usr/bin/python3 -I -S -B test.py",
            false,
            Duration::from_secs(15),
            &[],
            || false,
        )?;
        assert_eq!(result.status, Some(0), "{}", result.output);
        Ok(())
    }

    #[test]
    #[ignore = "inspects an unrelated tool folder inside the working copy"]
    fn an_ordinary_toolchain_is_not_an_agent() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::var("IEVOLVE_TEST_RUST_TOOLCHAIN")?;
        assert_eq!(probe(ExecutorId::Codex, &dir), Err("executor_installation"));
        Ok(())
    }
}
