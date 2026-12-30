//! Test-only measurements of reusing approved, masked staging inputs.

use super::*;
use ievolve_sandbox::SnapshotStats;
use ievolve_store::consent::ConsentStore;
use ievolve_tools::Project;
use secrecy::ExposeSecret;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;
type Text = Vec<(String, String)>;

const DEPENDENCY: &str = "vendor/units/src/lib.rs";

#[derive(PartialEq)]
struct Key {
    project: PathBuf,
    source: [u8; 32],
    scope: [u8; 32],
}

// One immutable entry per pinned project. Commands receive an owned copy.
// Deliberately no check result, output, host mount or persistent directory.
struct Entry {
    key: Key,
    files: Text,
    checksum: String,
}

struct Trial {
    project: Project,
    rules: Policy,
    consent: ConsentStore,
    tools: crate::SandboxToolGrant,
    toolchain: &'static str,
    secret: SecretString,
    approved: bool,
    generation: u64,
    entry: Option<Entry>,
}

struct Prepared {
    files: Text,
    hit: bool,
    scanned: usize,
    payload: usize,
    cache_write: usize,
}

fn hash_part(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

impl Trial {
    fn new(root: &Path, consent: ConsentStore) -> Test<Self> {
        let project = Project::open(root)?;
        Ok(Self {
            rules: policy(project.root())?,
            tools: crate::SandboxToolGrant::load(&consent, project.root())?,
            project,
            consent,
            toolchain: "fixture-toolchain-1",
            secret: "test-redaction-key".into(),
            approved: false,
            generation: 0,
            entry: None,
        })
    }

    // Staging approval is distinct from provider consent and tool grants.
    fn review(&mut self, approved: bool) {
        self.entry = None;
        self.generation += 1;
        self.approved = approved;
    }

    fn scope(&self) -> Test<[u8; 32]> {
        if !self.approved {
            return Err("staging not approved".into());
        }
        let root = self.project.root();
        let revision = self.consent.with_policy(root, |_, rev| rev)?;
        let tools = crate::SandboxToolGrant::load(&self.consent, root)?;
        if tools.record != self.tools.record {
            return Err("tool grant changed".into());
        }
        let access = self.rules.evaluate(&[Effect::Unknown]);
        let limits = access
            .sandbox
            .filter(|_| access.decision == Decision::Allow)
            .ok_or("policy no longer permits commands")?;
        let decision = |d| match d {
            Decision::Deny => 0,
            Decision::Ask => 1,
            Decision::Allow => 2,
        };
        let layers: Vec<_> = limits
            .layers()
            .map(|layer| {
                let rules: Vec<_> = layer
                    .rules()
                    .iter()
                    .map(|(effect, rule)| (effect, decision(*rule)))
                    .collect();
                (decision(layer.fallback()), rules)
            })
            .collect();
        let mut hash = Sha256::new();
        hash_part(
            &mut hash,
            &serde_json::to_vec(&(
                layers,
                limits.refusals(),
                self.generation,
                revision,
                self.toolchain,
                tools,
            ))?,
        );
        hash_part(&mut hash, self.secret.expose_secret().as_bytes());
        Ok(hash.finalize().into())
    }

    fn scan(&self) -> Test<(Source, [u8; 32], usize)> {
        let mut stats = ievolve_tools::ScanStats::default();
        let raw = permitted_inputs(&self.project, &self.rules, &self.secret, &mut stats)?;
        // Include every permitted name and byte before redaction, including
        // the dependency's sources and lockfile. Never trust size or mtime.
        let mut hash = Sha256::new();
        for (name, value) in &raw {
            hash_part(&mut hash, name.to_str().ok_or("invalid name")?.as_bytes());
            hash_part(&mut hash, value);
        }
        Ok((raw, hash.finalize().into(), stats.bytes))
    }

    fn prepare(
        &mut self,
        cache: bool,
        interleave: impl FnOnce(&mut Self) -> Test,
    ) -> Test<Prepared> {
        // Taking ownership first means every error path invalidates the entry.
        let previous = self.entry.take();
        let scope = self.scope()?;
        let (raw, source, first) = self.scan()?;
        let key = Key {
            project: self.project.root().into(),
            source,
            scope,
        };
        let valid = previous.filter(|e| {
            cache && key == e.key && crate::changes::acceptance::tree(&e.files) == e.checksum
        });
        let files = if let Some(entry) = &valid {
            drop(raw);
            entry.files.clone()
        } else {
            masked_inputs(raw, &self.secret)?
        };
        let stats = SnapshotStats::inspect(&files);
        if let Some(reason) = stats.blocked_by {
            return Err(reason.into());
        }
        // The fixed offline fixture has a single vendored dependency. This
        // checks availability only. The command must still run independently.
        for name in [
            "Cargo.lock",
            "Cargo.toml",
            "src/lib.rs",
            "vendor/units/Cargo.toml",
            DEPENDENCY,
        ] {
            if !files.iter().any(|(path, _)| path == name) {
                return Err("required input missing".into());
            }
        }
        interleave(self)?;
        if self.scope()? != scope {
            return Err("staging scope changed".into());
        }
        let (_, latest, second) = self.scan()?;
        if latest != source || self.scope()? != scope {
            return Err("staging inputs changed".into());
        }
        let payload = stats.bytes + stats.path_bytes;
        let hit = valid.is_some();
        if cache {
            self.entry = Some(valid.unwrap_or_else(|| Entry {
                key,
                files: files.clone(),
                checksum: crate::changes::acceptance::tree(&files),
            }));
        }
        Ok(Prepared {
            files,
            hit,
            scanned: first + second,
            payload,
            cache_write: if cache && !hit { payload } else { 0 },
        })
    }

    fn stage(&mut self) -> Test<Prepared> {
        self.prepare(true, |_| Ok(()))
    }
}

mod trials;
