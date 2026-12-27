//! Track only host work. Raw paths last only until the final comparison.
use super::{BTreeMap, BTreeSet, Inputs, Native, Pinned, Result, TrialUses, invalid};
use ievolve_store::packs::Measurements;
use std::time::Duration;

#[derive(Default)]
struct Cost {
    paths: BTreeSet<String>,
    elapsed: Duration,
    charged: u64,
    estimated: u64,
}

#[derive(Default)]
pub(crate) struct Metrics(BTreeMap<String, Cost>);

impl Metrics {
    pub(crate) fn matched(&mut self, pin: &Pinned, facts: &Inputs) {
        let cost = self.0.entry(pin.pin.id.clone()).or_default();
        // Classifications may concern a command or a general change. Only
        // literal matches against eligible paths justify automatic feedback.
        cost.paths.extend(
            facts
                .keys()
                .filter(|path| pin.pack.matches_path(path))
                .cloned(),
        );
    }

    pub(crate) fn elapsed(&mut self, id: &str, elapsed: Duration) {
        let cost = self.0.entry(id.into()).or_default();
        cost.elapsed = cost.elapsed.saturating_add(elapsed);
    }

    pub(super) fn charge(&mut self, id: &str, usage: ievolve_core::Usage) {
        let cost = self.0.entry(id.into()).or_default();
        cost.charged = cost
            .charged
            .saturating_add(usage.input)
            .saturating_add(usage.output);
    }

    // The pack budget reserves one token per supplied UTF-8 byte. Never
    // report that conservative estimate as measured provider usage.
    pub(crate) fn estimate(&mut self, id: &str, bytes: usize) {
        let cost = self.0.entry(id.into()).or_default();
        cost.estimated = cost.estimated.saturating_add(bytes as u64);
    }

    pub(super) fn finish(&self, id: &str, changed: Option<&[String]>, measured: &mut Measurements) {
        if let Some(cost) = self.0.get(id) {
            measured.extra_ms = cost.elapsed.as_millis().try_into().unwrap_or(u64::MAX);
            measured.extra_tokens = cost.charged;
            measured.estimated_tokens = cost.estimated;
            if measured.triggered
                && !cost.paths.is_empty()
                && let Some(changed) = changed
            {
                measured.unchanged = Some(!changed.iter().any(|path| {
                    if cfg!(windows) {
                        cost.paths.iter().any(|p| p.eq_ignore_ascii_case(path))
                    } else {
                        cost.paths.contains(path)
                    }
                }));
            }
        }
    }
}

impl Native {
    pub(crate) fn record_metrics(
        &self,
        uses: TrialUses,
        task: &str,
        message: usize,
        complete: bool,
    ) -> Result<()> {
        let metrics = std::mem::take(&mut self.state.lock().map_err(invalid)?.metrics);
        let changed = if complete && metrics.0.values().any(|c| !c.paths.is_empty()) {
            self.changes.final_delta(message)
        } else {
            None
        };
        uses.record_with(
            &self.access,
            &self.project,
            task,
            &metrics,
            changed.as_deref(),
        )
    }
}
