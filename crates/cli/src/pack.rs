use crate::args::{Pack, PackVersion};
use ievolve_runtime::CloudAccess;
use std::{error::Error, path::Path};

// serde_json already quotes shell-independent JSON syntax and C0 controls.
// Escape invisible Unicode in titles and reasons without changing their values.
fn terminal_json(text: String) -> String {
    let mut safe = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() || (!ch.is_ascii() && ch.escape_debug().count() > 1) {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                safe.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            safe.push(ch);
        }
    }
    safe
}

pub(super) fn output(project: &Path, command: &Pack) -> Result<String, Box<dyn Error>> {
    if matches!(command, Pack::Approve(_) | Pack::Confirm(_))
        && super::interactive::user(false, vec![]).is_none()
    {
        return Err("An interactive terminal is required for pack approval.".into());
    }
    let access = CloudAccess::system()?;
    let json = match command {
        Pack::Check { folder } => {
            let pack = ievolve_runtime::pack::check_pack(folder)?;
            return Ok(format!(
                "{} v{} passed static checks (cases={}, unapproved commands={}). Nothing ran. Benefit unproven.",
                pack.id(),
                pack.version(),
                pack.cases().len(),
                pack.check_count()
            ));
        }
        Pack::Add { folder } => serde_json::to_string(&access.add_pack(project, folder)?),
        Pack::List => serde_json::to_string(&access.inspect_packs(project)?).map(terminal_json),
        Pack::Show(PackVersion { pack, version }) => {
            serde_json::to_string(&access.inspect_pack(project, &pack.id, *version)?)
                .map(terminal_json)
        }
        Pack::Approve(PackVersion { pack, version }) => {
            serde_json::to_string(&access.approve_pack(project, &pack.id, *version)?)
                .map(terminal_json)
        }
        Pack::Confirm(PackVersion { pack, version }) => {
            serde_json::to_string(&access.confirm_pack(project, &pack.id, *version)?)
                .map(terminal_json)
        }
        Pack::Reject {
            pack,
            version,
            reason,
        } => {
            serde_json::to_string(&access.reject_pack_version(project, &pack.id, *version, reason)?)
                .map(terminal_json)
        }
        Pack::Disable(pack) => {
            serde_json::to_string(&access.disable_pack(project, &pack.id)?).map(terminal_json)
        }
        Pack::Rollback(pack) => {
            serde_json::to_string(&access.rollback_pack(project, &pack.id)?).map(terminal_json)
        }
        Pack::History(pack) => {
            serde_json::to_string(&access.pack_decisions(project, &pack.id)?).map(terminal_json)
        }
    };
    Ok(json?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Command, PackId, parse};

    #[test]
    fn approval_json_preserves_the_title_and_escapes_terminal_controls() -> serde_json::Result<()> {
        let raw = "A\u{202e}\u{2066}\u{7f}\x1b[2J 文档";
        let json = terminal_json(serde_json::to_string(raw)?);
        assert!(!json.contains(['\u{202e}', '\u{2066}', '\u{7f}', '\x1b']));
        assert_eq!(serde_json::from_str::<String>(&json)?, raw);
        Ok(())
    }

    fn parsed(args: &[&str]) -> Result<Pack, clap::Error> {
        let args = ["pack"].iter().chain(args).map(Into::into);
        match parse(args)?.command {
            Some(Command::Pack(pack)) => Ok(pack),
            _ => Err(crate::args::usage("expected a pack command")),
        }
    }

    fn chosen(version: Option<u32>) -> PackVersion {
        PackVersion {
            pack: compat(),
            version,
        }
    }

    fn compat() -> PackId {
        PackId {
            id: "compat".into(),
        }
    }

    #[test]
    fn accepts_drafts_and_selects_latest_or_exact_versions() -> Result<(), clap::Error> {
        let folder = "my pack".into();
        assert_eq!(parsed(&["add", "my pack"])?, Pack::Add { folder });
        assert_eq!(parsed(&["list"])?, Pack::List);
        for (action, command) in [
            ("show", Pack::Show as fn(PackVersion) -> Pack),
            ("approve", Pack::Approve),
            ("confirm", Pack::Confirm),
        ] {
            assert_eq!(parsed(&[action, "compat"])?, command(chosen(None)));
            assert_eq!(
                parsed(&[action, "compat", "4294967295"])?,
                command(chosen(Some(u32::MAX)))
            );
        }
        Ok(())
    }

    #[test]
    fn only_rejection_takes_a_version_and_reason() -> Result<(), clap::Error> {
        assert_eq!(
            parsed(&["reject", "compat", "2", "Wrong file scope"])?,
            Pack::Reject {
                pack: compat(),
                version: 2,
                reason: "Wrong file scope".into()
            }
        );
        for (action, command) in [
            ("disable", Pack::Disable(compat())),
            ("rollback", Pack::Rollback(compat())),
            ("history", Pack::History(compat())),
        ] {
            assert_eq!(parsed(&[action, "compat"])?, command);
        }
        Ok(())
    }

    #[test]
    fn decisions_require_explicit_arguments_and_cannot_choose_a_rollback_target() {
        for args in [
            &["reject"][..],
            &["reject", "compat"],
            &["reject", "compat", "1"],
            &["reject", "", "1", "wrong scope"],
            &["reject", "--all", "1", "wrong scope"],
            &["reject", "compat", "1", "  "],
            &["reject", "compat", "1", "--yes"],
            &["reject", "compat", "1", "two\nlines"],
            &["reject", "compat", "1", "wrong", "scope"],
        ] {
            assert!(parsed(args).is_err(), "{args:?}");
        }
        for action in ["disable", "rollback", "history"] {
            assert!(parsed(&[action]).is_err());
            assert!(parsed(&[action, ""]).is_err());
            assert!(parsed(&[action, "--all"]).is_err());
            assert!(parsed(&[action, "compat", "2"]).is_err());
        }
    }

    #[test]
    fn rejects_missing_arguments_and_approval_flags() {
        for args in [
            &[][..],
            &["add"],
            &["add", ""],
            &["show"],
            &["show", ""],
            &["show", "compat", "1", "2"],
            &["list", "compat"],
            &["approve"],
            &["approve", ""],
            &["approve", "--yes"],
            &["approve", "-y"],
            &["approve", "compat", "--yes"],
            &["approve", "compat", "1", "--yes"],
            &["confirm"],
            &["confirm", ""],
            &["confirm", "--yes"],
            &["confirm", "-y"],
            &["confirm", "compat", "--yes"],
            &["confirm", "compat", "2", "yes"],
            &["add", "folder", "--approve"],
            &["add", "--approve"],
            &["show", "compat", "--approve"],
        ] {
            assert!(parsed(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn an_invalid_version_never_falls_back_to_latest() {
        for value in ["", "0", "-1", "+1", "1.0", "v1", " 1", "4294967296"] {
            for action in ["show", "approve", "confirm"] {
                assert!(
                    parsed(&[action, "compat", value]).is_err(),
                    "{action} {value:?}"
                );
            }
            assert!(
                parsed(&["reject", "compat", value, "wrong scope"]).is_err(),
                "reject {value:?}"
            );
        }
    }

    #[test]
    fn check_reports_unproven_benefit_without_printing_commands() -> Result<(), Box<dyn Error>> {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/packs/external-message-compat");
        let line = output(Path::new("."), &Pack::Check { folder: sample })?;
        assert!(line.contains("external-message-compat v1"));
        assert!(line.contains("unapproved commands=1"));
        assert!(line.contains("Nothing ran."));
        assert!(line.contains("Benefit unproven."));
        assert!(!line.contains("python"));
        Ok(())
    }
}
