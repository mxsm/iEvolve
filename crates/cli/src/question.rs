use ievolve_core::RunError;
use ievolve_runtime::{CloudAccess, DEFAULT_LIMITS};
use std::{
    env,
    error::Error,
    ffi::OsString,
    io::{self, Write},
    path::Path,
};

fn micros(text: &str) -> Option<u64> {
    let (whole, fractional) = match text.split_once('.') {
        Some((_, "")) => return None,
        Some(pair) => pair,
        None => (text, ""),
    };
    if fractional.len() > 6
        || !whole
            .bytes()
            .chain(fractional.bytes())
            .all(|v| v.is_ascii_digit())
    {
        return None;
    }
    let fraction = format!("{fractional:0<6}").parse::<u64>().ok()?;
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(fraction)
        .filter(|n| *n > 0)
}

pub(super) async fn run(mut args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let mut limits = DEFAULT_LIMITS;
    let mut record = None;
    let mut dollars = false;
    let mut turns = false;
    while let [flag, value, rest @ ..] = args {
        match flag.to_str() {
            Some("--max-usd") if !dollars => {
                dollars = true;
                limits.usd_micros = value
                    .to_str()
                    .and_then(micros)
                    .ok_or("Invalid limit in USD")?;
            }
            Some("--max-turns") if !turns => {
                turns = true;
                limits.turns = value
                    .to_str()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or("Invalid limit on turns")?;
            }
            Some("--record") if cfg!(feature = "live") && record.is_none() => {
                record = Some(Path::new(value))
            }
            _ => return Err(super::USAGE.into()),
        }
        args = rest;
    }
    let goal = args
        .first()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
        .ok_or(super::USAGE)?;
    let project = env::current_dir()?.canonicalize()?;
    if let Some(output) = record
        && (!output.is_absolute()
            || output.try_exists()?
            || output
                .parent()
                .ok_or("Invalid recording path")?
                .canonicalize()?
                .starts_with(&project))
    {
        return Err("Use a new recording path outside the example project.".into());
    }
    let result = CloudAccess::system()?
        .question(&project, goal, limits, record, |event| {
            let mut out = io::stdout().lock();
            let write = || RunError {
                code: "output_failed".into(),
            };
            serde_json::to_writer(&mut out, &event).map_err(|_| write())?;
            out.write_all(b"\n")
                .and_then(|()| out.flush())
                .map_err(|_| write())
        })
        .await;
    if let Err(err) = &result
        && err.code == "project_consent_required"
    {
        eprintln!("Run ievolve egress allow openai in the project first.");
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimal_dollars_are_exact() {
        for (s, n) in [
            ("0.000001", 1),
            ("0.010", 10_000),
            ("3", 3_000_000),
            ("0.99", 990_000),
        ] {
            assert_eq!(micros(s), Some(n));
        }
        for bad in [
            "",
            "+2",
            "-3",
            "0",
            "1.",
            "2.0000001",
            "2e6",
            ".1",
            "18446744073709.551616",
        ] {
            assert_eq!(micros(bad), None);
        }
    }
}
