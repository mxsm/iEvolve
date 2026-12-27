//! Validate and save project packs without granting authority.
use ievolve_policy::pack::Pack;
mod approval;
#[cfg(test)]
pub(crate) use approval::test_canary;
mod catalog;
mod decisions;
pub(crate) mod monitoring;
pub use decisions::{DecisionRecord, Measurements, PackStatus, PackUse};
pub use ievolve_store::packs::{INACTIVE_DAYS, QUIET_TRIGGERS};
pub use monitoring::{Inspection, PackNotice};
pub(crate) mod evidence;
pub(crate) mod limits;
pub use catalog::{SavedPack, Source, Version};
use std::path::Path;
pub(crate) mod exercise;
pub(crate) mod history;
pub(crate) mod inputs;
pub(crate) mod judge;
pub(crate) mod native;
pub use history::{History, Hit};
pub(crate) mod offers;
pub(crate) mod practice;
pub(crate) mod proposal;
pub use offers::Offer;

pub fn check_pack(folder: &Path) -> Result<Pack, String> {
    read_pack(folder).map(|(_, pack)| pack)
}

fn read_pack(folder: &Path) -> Result<(Source, Pack), String> {
    let source = ievolve_tools::pack::read(folder).map_err(|_| {
        concat!(
            "Invalid pack directory. Provide SKILL.md, policy.toml, checks.toml and ",
            "1 to 32 cases/*.toml files. Use regular UTF-8 files up to 64 KiB each, without links."
        )
        .to_owned()
    })?;
    let pack = parse(&source)?;
    Ok((source, pack))
}

pub(crate) fn parse(source: &Source) -> Result<Pack, String> {
    let pack =
        ievolve_policy::pack::parse(&source.skill, &source.policy, &source.checks, &source.cases)?;
    if [pack.id(), pack.title()].iter().any(|value| {
        ievolve_tools::sensitive_snapshot_file(Path::new("policy.toml"), value.as_bytes())
    }) {
        return Err("Invalid pack ID or title".into());
    }
    Ok(pack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_example_pack_validates_offline() -> Result<(), String> {
        let example = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/packs/external-message-compat");
        check_pack(&example)?;
        Ok(())
    }

    #[test]
    fn escaped_sensitive_ids_cannot_reach_the_cli() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/packs/external-message-compat");
        fs::create_dir(root.join("cases"))?;
        let id = format!("s\\u006b-{}", "x".repeat(24));
        for name in [
            "SKILL.md",
            "policy.toml",
            "checks.toml",
            "cases/internal.toml",
            "cases/public.toml",
        ] {
            let text = fs::read_to_string(sample.join(name))?
                .replace(
                    "name: external-message-compat",
                    "name: \"external-message-compat\"",
                )
                .replace("external-message-compat", &id);
            fs::write(root.join(name), text)?;
        }
        assert!(check_pack(root).is_err());
        Ok(())
    }

    #[test]
    fn malformed_data_and_unlisted_scripts_never_run() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("cases"))?;
        let marker = root.join("ran");
        let script = format!("echo ran > \"{}\"", marker.display());
        fs::write(root.join("SKILL.md"), &script)?;
        fs::write(root.join("checks.toml"), format!("command = '{script}'"))?;
        fs::write(root.join("policy.toml"), "invalid = [")?;
        fs::write(root.join("cases/example.toml"), "invalid = [")?;
        assert!(check_pack(root).is_err());
        fs::write(root.join("setup.sh"), script)?;
        assert!(check_pack(root).is_err());
        assert!(!marker.try_exists()?);
        Ok(())
    }
}
