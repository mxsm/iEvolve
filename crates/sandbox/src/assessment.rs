//! A successful launch alone cannot establish confinement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Windows,
    Unsupported,
    Python,
    Bubblewrap,
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assessment {
    pub desktop_blocked: bool,
    pub ssh_blocked: bool,
    pub network_blocked: bool,
    pub edit_allowed: bool,
}

impl Assessment {
    pub fn passed(&self) -> bool {
        self.desktop_blocked && self.ssh_blocked && self.network_blocked && self.edit_allowed
    }
}

#[cfg(any(target_os = "linux", test))]
fn decode(output: &[u8]) -> Result<Assessment, Fault> {
    let Some([a, b, c, d, b'\n']) = output.strip_prefix(b"IEVOLVE-PROBES ") else {
        return Err(Fault::Inconclusive);
    };
    let flag = |value: &u8| match value {
        b'0' => Ok(false),
        b'1' => Ok(true),
        _ => Err(Fault::Inconclusive),
    };
    Ok(Assessment {
        desktop_blocked: flag(a)?,
        ssh_blocked: flag(b)?,
        network_blocked: flag(c)?,
        edit_allowed: flag(d)?,
    })
}

#[cfg(windows)]
pub use super::windows::assess;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn assess() -> Result<Assessment, Fault> {
    Err(Fault::Unsupported)
}

#[cfg(target_os = "linux")]
use super::{Duration, Outcome, Process};

#[cfg(target_os = "linux")]
/// Check fixed prerequisites separately so a missing tool never masquerades as isolation.
pub fn assess() -> Result<Assessment, Fault> {
    let mut spec = super::linux::environment();
    let check = "test -x /usr/bin/python3 || exit 11; test -x /usr/bin/bwrap || exit 12";
    spec.args
        .extend(["/bin/sh", "-c", check].map(std::ffi::OsString::from));
    spec.timeout = Duration::from_secs(15);
    spec.stdout_only = true;
    match Process::spawn(spec)
        .and_then(Process::wait)
        .map_err(|_| Fault::Inconclusive)?
        .outcome
    {
        Outcome::Exited(0) => {}
        Outcome::Exited(11) => return Err(Fault::Python),
        Outcome::Exited(12) => return Err(Fault::Bubblewrap),
        _ => return Err(Fault::Inconclusive),
    }
    let mut spec = super::launcher("probe", &[]).map_err(|_| Fault::Inconclusive)?;
    spec.timeout = Duration::from_secs(20);
    let report = Process::spawn(spec)
        .and_then(Process::wait)
        .map_err(|_| Fault::Inconclusive)?;
    if report.outcome != Outcome::Exited(0) {
        return Err(Fault::Inconclusive);
    }
    decode(&report.output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_missing_or_unexpected_result_never_establishes_readiness() {
        assert!(decode(b"IEVOLVE-PROBES 111\n").is_err());
        assert!(decode(b"IEVOLVE-PROBES 1111\nextra").is_err());
        assert!(decode(b"IEVOLVE-PROBES 111x\n").is_err());
        for flags in ["0111", "1011", "1101", "1110"] {
            let result = decode(format!("IEVOLVE-PROBES {flags}\n").as_bytes());
            assert!(matches!(result,Ok(v) if !v.passed()));
        }
    }

    #[test]
    #[ignore = "starts the real sandbox"]
    fn every_boundary_is_probed_inside_the_namespace() {
        assert_eq!(
            assess(),
            Ok(Assessment {
                desktop_blocked: true,
                ssh_blocked: true,
                network_blocked: true,
                edit_allowed: true
            })
        );
    }
}
