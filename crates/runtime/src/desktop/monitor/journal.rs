//! Derive progress and delivery from visible journals without taking a controller lease.
use super::*;
use crate::{
    Refusal,
    desktop::{
        CheckOutcome, Desktop, ExecutorId, Sequence, SessionPages, SessionSummary, Snapshot,
        client::{reason, refused, route},
    },
};
use ievolve_core::{AgentEvent, CheckResult, ChildState, Verdict};
use std::collections::BTreeMap;
use time::OffsetDateTime;

#[cfg(test)]
mod tests;

fn end(result: &CheckResult) -> u64 {
    result.started_ms.saturating_add(result.duration_ms)
}

fn stamp(ms: u64) -> String {
    let Ok(at) = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000) else {
        return "—".into();
    };
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        at.date(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

pub(in crate::desktop) fn finished(result: &CheckResult) -> String {
    stamp(end(result))
}

fn active(status: &Status) -> bool {
    matches!(status, Status::Now | Status::Ask | Status::Term)
}

impl Desktop {
    pub fn evidence(&self, id: &str) -> Result<Snapshot<DeliveryEvidence>, Refusal> {
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let catalog = self.projects()?;
        let row = catalog
            .data
            .iter()
            .flat_map(|p| &p.sessions)
            .find(|s| s.id == id)
            .ok_or_else(|| refused("session_missing"))?;
        let pages = self.access.session_pages(&path, session).map_err(reason)?;
        let panel = pages.panel(active(&row.status)).map_err(reason)?;
        let criteria = pages.receipts(panel.criteria).map_err(reason)?;
        let files = pages.files().map_err(reason)?;
        let withheld = files.iter().filter(|f| f.is_none()).count();
        self.access.recent_project(project).map_err(reason)?;
        Ok(Snapshot {
            seq: pages.sequence(),
            data: DeliveryEvidence {
                id: id.into(),
                checks: panel.checks,
                verdict: panel.verdict,
                publication: panel.publication,
                criteria,
                files: files.into_iter().flatten().collect(),
                withheld: u32::try_from(withheld).map_err(|_| refused("output_too_large"))?,
            },
        })
    }
}

struct Progress {
    task: MonitorTask,
    times: Vec<Option<u64>>,
    usage: Option<u64>,
}

impl Progress {
    fn read(
        pages: SessionPages,
        row: SessionSummary,
        project: &str,
        can_interrupt: bool,
    ) -> Result<Self, Refusal> {
        let panel = pages.panel(active(&row.status)).map_err(reason)?;
        let transcript = &pages.transcript;
        let status = match (&row.status, &panel.verdict) {
            (Status::Idle, _) if transcript.failure.is_some() => Status::Bad,
            (Status::Idle, Some(CheckOutcome::Passed)) => Status::Done,
            (Status::Idle, Some(CheckOutcome::Failed)) => Status::Bad,
            _ => row.status,
        };
        let who = match ExecutorId::saved(transcript.agent.as_deref()) {
            ExecutorId::Codex => "Codex",
            ExecutorId::Pi => "Pi",
            ExecutorId::Dsh => "DSH",
            _ => "iEvolve",
        };
        let mut usage = None;
        let mut longest_run = None;
        // Child IDs and snapshots stay in the journal. A reader's ordinal
        // follows first appearance, even when several finish out of order.
        let mut ordinals = BTreeMap::new();
        let mut readers = Vec::new();
        for (_, event) in &transcript.events {
            if let AgentEvent::Timing(timing) = event
                && matches!(timing.work, ievolve_core::Work::Run)
            {
                longest_run = longest_run.max(Some(timing.elapsed_ms));
            }
            if let AgentEvent::Child(child) = event {
                let state = match child.state {
                    ChildState::Running if active(&status) => ReaderState::Running,
                    ChildState::Running => ReaderState::Unconfirmed,
                    ChildState::Completed => ReaderState::Completed,
                    ChildState::Failed => ReaderState::Failed,
                    ChildState::Cancelled => ReaderState::Cancelled,
                    ChildState::Interrupted => ReaderState::Interrupted,
                    ChildState::Stale => ReaderState::Stale,
                };
                let summary = ReaderSummary {
                    state,
                    requests: child.requests,
                    input: child.tokens.input.to_string(),
                    output: child.tokens.output.to_string(),
                    usd_micros: child.usd_micros.to_string(),
                };
                let index = *ordinals.entry(&child.child).or_insert(readers.len());
                if index == readers.len() {
                    readers.push(summary);
                } else {
                    readers[index] = summary;
                }
            }
            if let AgentEvent::Usage { tokens, .. } = event {
                let count = usage.get_or_insert(0u64);
                *count = count
                    .saturating_add(tokens.input)
                    .saturating_add(tokens.output);
            }
        }
        let mut task = MonitorTask {
            longest_run_ms: longest_run.map(|ms| ms.to_string()),
            project: Some(project.to_owned()),
            when: row.when,
            readers: (!readers.is_empty()).then_some(readers),
            caption: panel.caption,
            who: who.into(),
            name: format!("{project} · {}", row.name),
            route: MonitorRoute::try_from(format!("/session/{}", row.id)).map_err(refused)?,
            id: row.id,
            status,
            can_interrupt: Some(can_interrupt),
            verdict: panel.verdict,
            doing: format!("{} / {}", panel.checks.passed, panel.checks.total),
            used: usage.map(|n| n.to_string()).unwrap_or_else(|| "—".into()),
            total: panel.checks.total,
            points: vec![],
        };
        let mut times = vec![];
        let mut passed = vec![false; transcript.checks.len()];
        // Compare like for like. Keep earlier attempts with the same requirements.
        let start = transcript
            .events
            .iter()
            .rposition(|(_, event)| match event {
                AgentEvent::Rewound { .. } => true,
                AgentEvent::Acceptance(checks) => checks != &transcript.checks,
                _ => false,
            })
            .map_or(0, |i| i + 1);
        let mut finalized = false;
        for (_, event) in &transcript.events[start..] {
            let (when, kind, title) = match event {
                AgentEvent::Session { .. } | AgentEvent::Acceptance(_) => {
                    passed.fill(false);
                    finalized = false;
                    continue;
                }
                AgentEvent::Checked(r) => {
                    if finalized {
                        passed.fill(false);
                        finalized = false;
                    }
                    let Some(index) = transcript.checks.iter().position(|c| c == &r.check) else {
                        continue;
                    };
                    passed[index] = matches!(r.verdict, Verdict::Passed);
                    (
                        Some(end(r)),
                        mark(r.verdict),
                        panel.criteria[index].name.clone(),
                    )
                }
                AgentEvent::Summary {
                    checks, verdict, ..
                } => {
                    finalized = true;
                    for (index, check) in transcript.checks.iter().enumerate() {
                        passed[index] = checks
                            .iter()
                            .rev()
                            .find(|r| r.check == *check)
                            .is_some_and(|r| r.verdict == Verdict::Passed);
                    }
                    (checks.iter().map(end).max(), mark(*verdict), String::new())
                }
                _ => continue,
            };
            let count = passed.iter().filter(|ok| **ok).count() as u32;
            task.points.push(TrailPoint {
                time: when.map(stamp).unwrap_or_else(|| "—".into()),
                x: 0.,
                passed: count,
                kind,
                title,
            });
            times.push(when);
        }
        // No timestamp is invented for a fresh attempt or an in-flight check.
        if task
            .points
            .last()
            .is_some_and(|p| p.passed != panel.checks.passed)
        {
            task.points.push(TrailPoint {
                time: "—".into(),
                x: 0.,
                passed: panel.checks.passed,
                kind: if panel.checks.running > 0 {
                    TrailKind::Now
                } else {
                    TrailKind::Idle
                },
                title: String::new(),
            });
            times.push(None);
        }
        Ok(Self { task, times, usage })
    }
}

fn mark(verdict: Verdict) -> TrailKind {
    match verdict {
        Verdict::Passed => TrailKind::Ok,
        Verdict::Failed => TrailKind::Bad,
        Verdict::NotVerified => TrailKind::Idle,
    }
}

impl Desktop {
    pub fn overview(&self) -> Result<Snapshot<Overview>, Refusal> {
        let mut rows = vec![];
        let mut totals = RecordedTotals {
            completed: 0,
            failed: 0,
            unavailable: 0,
        };
        for project in self.projects()?.data {
            let Some(id) = project.id else { continue };
            if project.available != Some(true) {
                totals.unavailable += 1;
                continue;
            }
            let Ok(path) = self.access.recent_project(&id) else {
                totals.unavailable += 1;
                continue;
            };
            let mut group = vec![];
            for row in project.sessions {
                let (_, session) = route(&row.id)?;
                let can_interrupt = self.tasks.running(&row.id);
                match self
                    .access
                    .session_pages(&path, session)
                    .map_err(reason)
                    .and_then(|pages| Progress::read(pages, row, &project.name, can_interrupt))
                {
                    Ok(task) => group.push(task),
                    Err(_) => totals.unavailable += 1,
                }
            }
            if self.access.recent_project(&id).is_ok() {
                rows.extend(group)
            } else {
                totals.unavailable += 1;
            }
        }
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: chart(rows, totals),
        })
    }
}

fn chart(rows: Vec<Progress>, mut stats: RecordedTotals) -> Overview {
    let times = rows
        .iter()
        .flat_map(|row| row.times.iter().copied().flatten());
    let from = times.clone().min().unwrap_or_default();
    let to = times.max().unwrap_or_default();
    let mut overview = Overview {
        tasks: vec![],
        running: 0,
        waiting: 0,
        done_today: 0,
        blocked_today: 0,
        events: vec![],
        ticks: vec![],
        tokens: vec![],
        recorded: None,
    };
    if from < to {
        overview.ticks.push(TimelineTick {
            label: stamp(from),
            x: 0.,
        });
        overview.ticks.push(TimelineTick {
            label: stamp(to),
            x: 50.,
        });
    }
    let mut recent = vec![];
    let mut usage = BTreeMap::<String, u128>::new();
    for Progress {
        mut task,
        times,
        usage: tokens,
    } in rows
    {
        match task.status {
            Status::Now | Status::Term => overview.running += 1,
            Status::Ask => overview.waiting += 1,
            Status::Done => stats.completed += 1,
            Status::Bad => stats.failed += 1,
            Status::Idle => {}
        }
        let mut x = 0.0_f64;
        for (p, at) in task.points.iter_mut().zip(times) {
            if let Some(at) = at {
                x = x.max(50. * at.saturating_sub(from) as f64 / (to - from).max(1) as f64);
                recent.push((
                    at,
                    MonitorEvent {
                        time: p.time.clone(),
                        mark: EventMark::Trail(p.kind.clone()),
                        text: format!("{} · {} / {}", task.name, p.passed, task.total),
                    },
                ));
            }
            p.x = x;
        }
        if let Some(n) = tokens {
            *usage.entry(task.who.clone()).or_default() += u128::from(n);
        }
        overview.tasks.push(task);
    }
    let total = usage.values().sum::<u128>();
    overview.tokens = usage
        .into_iter()
        .map(|(who, n)| TokenShare {
            who,
            text: n.to_string(),
            share: (n * 100).checked_div(total).map(|s| s as u32),
        })
        .collect();
    recent.sort_by_key(|(time, _)| *time);
    overview.events = recent.into_iter().rev().take(8).map(|(_, e)| e).collect();
    overview.recorded = Some(stats);
    overview
}
