//! Project configuration is read once by the host. Only the selected, typed
//! command is handed to a session. Validate the other platform's text too.
use super::{CONFIG, Result, error};
use ievolve_core::{Check, CheckShell};
use ievolve_store::redact::redact;
use ievolve_tools::Project;
use secrecy::SecretString;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Definition {
    Single(Check),
    Pair {
        requirement: String,
        commands: Commands,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Commands {
    #[serde(rename = "posix-sh")]
    posix: String,
    powershell: String,
}

fn parse(bytes: &[u8], key: &SecretString, native: CheckShell) -> Result<Vec<Check>> {
    let invalid = || error("invalid_check");
    if bytes.len() > 128 * 1024 {
        return Err(invalid());
    }
    let definitions: Vec<Definition> = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let validate = |check: Check| {
        if !ievolve_supervisor::valid_check(&check)
            || redact(&check.requirement, key) != check.requirement
            || redact(&check.command, key) != check.command
        {
            return Err(invalid());
        }
        Ok(check)
    };
    definitions
        .into_iter()
        .map(|definition| match definition {
            Definition::Single(check) => validate(check),
            Definition::Pair {
                requirement,
                commands,
            } => {
                let posix = validate(Check {
                    requirement: requirement.clone(),
                    shell: CheckShell::PosixSh,
                    command: commands.posix,
                })?;
                let windows = validate(Check {
                    requirement,
                    shell: CheckShell::PowerShell,
                    command: commands.powershell,
                })?;
                Ok(match native {
                    CheckShell::PosixSh => posix,
                    CheckShell::PowerShell => windows,
                })
            }
        })
        .collect()
}

pub(crate) fn project_checks(project: &Path, key: &SecretString) -> Result<Vec<Check>> {
    match Project::open(project)?
        .current(CONFIG)
        .map_err(|_| error("invalid_check"))?
    {
        None => Ok(vec![]),
        Some(bytes) => parse(&bytes, key, CheckShell::native()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CheckShell::{PosixSh, PowerShell};

    #[test]
    fn explicit_pairs_select_one_command_without_dropping_incompatible_checks() -> Result<()> {
        let bytes = br#"[
            {"requirement":"legacy","command":"exit 0"},
            {"requirement":"windows","command":"exit 0","shell":"powershell"},
            {"requirement":"portable","commands":{"posix-sh":"test -f code","powershell":"Test-Path code"}}
        ]"#;
        for (native, command) in [(PosixSh, "test -f code"), (PowerShell, "Test-Path code")] {
            let checks = parse(bytes, &SecretString::from(""), native)?;
            assert_eq!(checks.len(), 3);
            assert_eq!(checks[0].shell, PosixSh);
            assert_eq!(checks[1].shell, PowerShell);
            assert_eq!(checks[2].shell, native);
            assert_eq!(checks[2].command, command);
        }
        Ok(())
    }

    #[test]
    fn malformed_unknown_and_sensitive_alternatives_fail_before_selection() {
        let key = SecretString::from("secret-test-key-000123456789");
        for input in [
            r#"{"command":"exit 0","shell":"cmd"}"#,
            r#"{"command":"exit 0","shell":null}"#,
            r#"{"commands":{"posix-sh":"ok"}}"#,
            r#"{"commands":{"posix-sh":"ok","powershell":" "}}"#,
            r#"{"commands":{"posix-sh":"ok","powershell":"secret-test-key-000123456789"}}"#,
            r#"{"command":"ok","commands":{"posix-sh":"ok","powershell":"ok"}}"#,
            r#"{"commands":{"posix-sh":"ok","powershell":"ok","cmd":"ok"}}"#,
        ] {
            let data = input.replacen('{', r#"{"requirement":"suite","#, 1);
            let json = format!("[{data}]");
            for shell in [PosixSh, PowerShell] {
                assert!(parse(json.as_bytes(), &key, shell).is_err(), "{input}");
            }
        }
    }
}
