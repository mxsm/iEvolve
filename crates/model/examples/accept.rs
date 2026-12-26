//! Accept reviewed requests while keeping the original responses and provenance.
use ievolve_model::Recording;
use std::{env, error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [recording, requests] = args.as_slice() else {
        return Err("usage: cargo replay-accept RECORDING.json REQUESTS.json".into());
    };
    let mut session = Recording::load(recording)?;
    let replacements = serde_json::from_slice(&fs::read(requests)?)
        .map_err(|_| "expected an array of complete model requests")?;
    session.accept(replacements)?;
    session.save(recording)?;
    println!("Accepted {} requests", session.turns.len());
    Ok(())
}
