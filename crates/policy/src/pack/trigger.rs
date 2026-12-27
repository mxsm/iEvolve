//! Offline trigger evaluation. No command runner, grant, or task handle is available.
use super::{Action, Budget, Pack, Uncertain};
use crate::Moment;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Unapproved,
    Disabled,
    Approved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    No,
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Unapproved,
    Disabled,
    Excluded,
    Path,
    NoMatch,
    Answer(Answer),
    NoModel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Apply,
    Skip,
    Ask,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Record {
    pub id: String,
    pub version: u32,
    pub diff_hash: String,
    pub reason: Reason,
    pub outcome: Outcome,
    pub cached: bool,
}

/// Keep one log per project. Hosts may save it with the project's trial data.
/// The answer cache contains digests, never questions or changed text.
#[derive(Serialize, Deserialize, Default)]
pub struct Trials {
    answers: BTreeMap<String, Answer>,
    log: Vec<Record>,
}

#[derive(Clone, Copy)]
pub struct FileDiff<'a> {
    pub path: &'a str,
    pub diff: &'a [u8],
}

fn fingerprint(files: &[FileDiff<'_>]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for file in files {
        hash.update(Sha256::digest(file.path));
        hash.update(Sha256::digest(file.diff));
    }
    hash.finalize().into()
}

pub struct Change<'a> {
    pub files: Vec<FileDiff<'a>>,
    pub model: Option<&'a str>,
}

pub struct Selected<'a> {
    pub pack: &'a Pack,
    pub action: &'a Action,
}

#[derive(Default)]
pub struct Plan<'a> {
    pub actions: Vec<Selected<'a>>,
    pub extra: Budget,
    pub retry_limit: Option<u32>,
}

impl Action {
    pub fn moment(&self) -> Moment {
        match self {
            Self::InjectGuidance { at, .. }
            | Self::LoadSkill { at }
            | Self::RequireEvidence { at, .. }
            | Self::RunCheck { at, .. }
            | Self::LimitRetry { at, .. } => *at,
        }
    }
}

impl Trials {
    pub fn records(&self) -> &[Record] {
        &self.log
    }

    pub fn evaluate<'a>(
        &mut self,
        packs: &[(&'a Pack, State)],
        change: Change<'_>,
        cap: Budget,
        ask: impl FnMut(&str, &[FileDiff<'_>], &str) -> Answer,
    ) -> Result<Plan<'a>, String> {
        self.evaluate_with_failure(packs, change, cap, None, ask)
    }

    /// A failed command is context for classification only. Its empty path
    /// distinguishes it from every valid project path in the answer cache.
    pub fn evaluate_with_failure<'a, 'f>(
        &mut self,
        packs: &[(&'a Pack, State)],
        change: Change<'f>,
        cap: Budget,
        failure: Option<&'f str>,
        mut ask: impl FnMut(&str, &[FileDiff<'_>], &str) -> Answer,
    ) -> Result<Plan<'a>, String> {
        if change.files.iter().any(|file| !crate::relative(file.path))
            || change.model.is_some_and(|model| !super::text(model))
        {
            return Err("invalid change path or model".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        if packs.iter().any(|(pack, _)| !seen.insert(pack.id())) {
            return Err("select one version per pack".into());
        }
        let mut plan = Plan::default();
        let mut facts = change.files.clone();
        let command = failure.map(|value| FileDiff {
            path: "",
            diff: value.as_bytes(),
        });
        facts.extend(command);
        let digest = hex::encode(fingerprint(&facts));
        for &(pack, state) in packs {
            let mut record = Record {
                id: pack.id().into(),
                version: pack.version(),
                diff_hash: digest.clone(),
                reason: Reason::NoMatch,
                outcome: Outcome::Skip,
                cached: false,
            };
            match state {
                State::Unapproved => record.reason = Reason::Unapproved,
                State::Disabled => record.reason = Reason::Disabled,
                State::Approved => self.decide(pack, &change, command, &mut record, &mut ask),
            }
            if record.outcome == Outcome::Apply {
                plan.add(pack, cap);
            }
            self.log.push(record);
        }
        plan.finish();
        Ok(plan)
    }

    fn decide<'f>(
        &mut self,
        pack: &Pack,
        change: &Change<'f>,
        failure: Option<FileDiff<'f>>,
        record: &mut Record,
        ask: &mut impl FnMut(&str, &[FileDiff<'_>], &str) -> Answer,
    ) {
        let mut eligible = Vec::new();
        for file in &change.files {
            let path = file.path;
            if pack.excluded.iter().any(|rule| rule.is_match(path)) {
                continue;
            }
            eligible.push(*file);
            if pack.matches.iter().any(|rule| rule.is_match(path)) {
                record.reason = Reason::Path;
                record.outcome = Outcome::Apply;
                return;
            }
        }
        if eligible.is_empty() && (!change.files.is_empty() || failure.is_none()) {
            if !change.files.is_empty() {
                record.reason = Reason::Excluded;
            }
            return;
        }
        eligible.extend(failure);
        let Some(question) = pack.policy.trigger.question.as_deref() else {
            return;
        };
        let Some(model) = change.model else {
            record.reason = Reason::NoModel;
            record.outcome = Outcome::Ask;
            return;
        };

        // Each component has fixed width. An answer cannot cover a different
        // question, diff or model by moving a separator in untrusted text.
        let mut hash = Sha256::new();
        hash.update(Sha256::digest(question));
        hash.update(fingerprint(&eligible));
        hash.update(Sha256::digest(model));
        let key = hex::encode(hash.finalize());
        let answer = match self.answers.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => {
                record.cached = true;
                *entry.get()
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                *entry.insert(ask(question, &eligible, model))
            }
        };
        record.reason = Reason::Answer(answer);
        record.outcome = match answer {
            Answer::Yes => Outcome::Apply,
            Answer::No => Outcome::Skip,
            Answer::Uncertain => match pack.on_uncertain() {
                Uncertain::Apply => Outcome::Apply,
                Uncertain::Skip => Outcome::Skip,
                Uncertain::Ask => Outcome::Ask,
            },
        };
    }
}

impl<'a> Plan<'a> {
    fn add(&mut self, pack: &'a Pack, cap: Budget) {
        let requested = pack.budget();
        self.extra.extra_tokens = cap.extra_tokens.min(
            self.extra
                .extra_tokens
                .saturating_add(requested.extra_tokens),
        );
        self.extra.extra_seconds = cap.extra_seconds.min(
            self.extra
                .extra_seconds
                .saturating_add(requested.extra_seconds),
        );
        for action in &pack.policy.action {
            if let Action::LimitRetry { max, .. } = action {
                self.retry_limit = Some(self.retry_limit.map_or(*max, |prior| prior.min(*max)));
            }
            self.actions.push(Selected { pack, action });
        }
    }

    fn finish(&mut self) {
        self.actions
            .sort_by_key(|item| (item.action.moment(), item.pack.priority(), item.pack.id()));
        // Keep every independent check and evidence request, even if two packs
        // use the same name. Only retry limits can subsume one another.
        let mut limit = self.retry_limit;
        self.actions.retain(|item| match item.action {
            Action::LimitRetry { max, .. } if limit == Some(*max) => {
                limit = None;
                true
            }
            Action::LimitRetry { .. } => false,
            _ => true,
        });
    }
}
