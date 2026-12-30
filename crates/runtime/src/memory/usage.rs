//! Keep the previous loaded/used fields for readers of historical sessions.
use super::{CloudAccess, MemoryView, Path, Result, Store, json, store_error};
use std::collections::BTreeMap;

#[derive(Default)]
struct Run {
    reasons: BTreeMap<i64, String>,
    delivered: Vec<i64>,
    cited: Vec<i64>,
    verified: Vec<i64>,
    historical: Vec<i64>,
    loaded: Vec<i64>,
    used: Vec<i64>,
}

fn current(access: &CloudAccess, project: &Path) -> Option<String> {
    let state = access.consent.state_root(project, false).ok()?;
    let shadow = crate::changes::Files::shadow(&state).ok()?;
    let workspace = ievolve_workspace::Workspace::open_existing(project, &shadow).ok()?;
    Some(workspace.current_snapshot().ok()??.to_string())
}

pub(super) fn inspect(
    access: &CloudAccess,
    project: &Path,
    store: &Store,
    session: &str,
) -> Result<MemoryView> {
    let trace = store.memory_trace(session).map_err(store_error)?;
    let snapshot = trace
        .rows
        .iter()
        .any(|row| row.snapshot.is_some())
        .then(|| current(access, project))
        .flatten();
    let mut runs = BTreeMap::<i64, Run>::new();
    for row in trace.rows {
        let run = runs.entry(row.run).or_default();
        if row.delivered || row.reason.is_none() {
            run.loaded.push(row.id);
            run.used.extend(row.cited.then_some(row.id));
        }
        if let Some(reason) = row.reason {
            run.reasons.insert(row.id, reason);
        } else {
            run.historical.push(row.id);
        }
        if row.delivered {
            run.delivered.push(row.id);
            run.cited.extend(row.cited.then_some(row.id));
            if row.snapshot.is_some() && row.snapshot == snapshot {
                run.verified.push(row.id);
            }
        }
    }
    let mut view = MemoryView::default();
    for (run, data) in runs {
        let selected = data.reasons.keys().collect::<Vec<_>>();
        let counts = serde_json::json!({
            "selected":selected.len(), "delivered":data.delivered.len(),
            "cited":data.cited.len(), "verified":data.verified.len(),
            "unknown":data.delivered.len() - data.verified.len(),
        });
        view.lines.push(json(&serde_json::json!({
            "run":run,"loaded":data.loaded,"used":data.used,
            "selected":selected,"reasons":data.reasons,"delivered":data.delivered,
            "cited":data.cited,"verified":data.verified,
            "historical":data.historical,"counts":counts,"truncated":trace.truncated,
        }))?);
    }
    Ok(view)
}
