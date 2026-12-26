//! Batch adjacent deltas without moving them past a different event.
use ievolve_core::{AgentEvent, RunError};
use std::time::{Duration, Instant};

pub(crate) const INTERVAL: Duration = Duration::from_millis(30);
const MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Thinking,
}

struct Pending {
    kind: Kind,
    started: Instant,
    text: String,
}

pub(crate) struct Batch {
    pending: Option<Pending>,
}

impl Batch {
    pub(crate) fn new() -> Self {
        Self { pending: None }
    }

    pub(crate) fn push(
        &mut self,
        event: AgentEvent,
        emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
    ) -> Result<(), RunError> {
        self.push_at(event, Instant::now(), emit)
    }

    fn push_at(
        &mut self,
        event: AgentEvent,
        now: Instant,
        emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
    ) -> Result<(), RunError> {
        let (kind, delta) = match event {
            AgentEvent::Text(s) => (Kind::Text, s),
            AgentEvent::Thinking(s) => (Kind::Thinking, s),
            event => {
                self.flush(emit)?;
                return emit(event);
            }
        };
        // A busy provider may keep the receive loop ready across timer ticks.
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.kind != kind || now.duration_since(p.started) >= INTERVAL)
        {
            self.flush(emit)?;
        }
        let mut rest = delta.as_str();
        loop {
            let pending = self.pending.get_or_insert_with(|| Pending {
                kind,
                started: now,
                text: String::new(),
            });
            let end = rest.floor_char_boundary(MAX_BYTES - pending.text.len());
            pending.text.push_str(&rest[..end]);
            rest = &rest[end..];
            if pending.text.len() == MAX_BYTES || !rest.is_empty() {
                self.flush(emit)?;
            }
            if rest.is_empty() {
                return Ok(());
            }
        }
    }

    pub(crate) fn flush(
        &mut self,
        emit: &mut impl FnMut(AgentEvent) -> Result<(), RunError>,
    ) -> Result<(), RunError> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };
        emit(match pending.kind {
            Kind::Text => AgentEvent::Text(pending.text),
            Kind::Thinking => AgentEvent::Thinking(pending.text),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentEvent::{Discarded, Text, Thinking};

    #[test]
    fn switches_and_barriers_preserve_event_order() -> Result<(), RunError> {
        let mut batch = Batch::new();
        let now = Instant::now();
        let mut output = vec![];
        let mut emit = |event| {
            output.push(event);
            Ok(())
        };
        for event in [
            Thinking("inspect".into()),
            Thinking(" first".into()),
            Text("try".into()),
            Text(" again".into()),
            Discarded,
            Text("final".into()),
            AgentEvent::ToolFinished {
                id: "a".into(),
                ok: true,
            },
            Text("after".into()),
        ] {
            batch.push_at(event, now, &mut emit)?;
        }
        batch.flush(&mut emit)?;
        batch.flush(&mut emit)?;
        assert_eq!(
            output,
            [
                Thinking("inspect first".into()),
                Text("try again".into()),
                Discarded,
                Text("final".into()),
                AgentEvent::ToolFinished {
                    id: "a".into(),
                    ok: true
                },
                Text("after".into()),
            ]
        );
        Ok(())
    }

    #[test]
    fn steady_deltas_do_not_reset_the_time_window() -> Result<(), RunError> {
        let mut batch = Batch::new();
        let now = Instant::now();
        let mut output = vec![];
        for (offset, value) in [(0, "a"), (10, "b"), (29, "c"), (30, "d")] {
            batch.push_at(
                Text(value.into()),
                now + Duration::from_millis(offset),
                &mut |event| {
                    output.push(event);
                    Ok(())
                },
            )?;
        }
        assert_eq!(output, [Text("abc".into())]);
        batch.flush(&mut |event| {
            output.push(event);
            Ok(())
        })?;
        assert_eq!(output, [Text("abc".into()), Text("d".into())]);
        Ok(())
    }

    #[test]
    fn large_deltas_are_bounded_without_splitting_unicode() -> Result<(), RunError> {
        for kind in [Text as fn(String) -> AgentEvent, Thinking] {
            let mut batch = Batch::new();
            let mut actual = String::new();
            let mut emit = |event| {
                let (Text(s) | Thinking(s)) = &event else {
                    panic!("unexpected event")
                };
                assert!(s.len() <= MAX_BYTES);
                assert_eq!(event, kind(s.clone()));
                actual.push_str(s);
                Ok(())
            };
            let prefix = "x".repeat(MAX_BYTES - 1);
            let body = "中文🚀".repeat(MAX_BYTES);
            batch.push(kind(prefix.clone()), &mut emit)?;
            batch.push(kind(body.clone()), &mut emit)?;
            batch.flush(&mut emit)?;
            assert_eq!(actual, prefix + &body);
        }
        Ok(())
    }

    #[test]
    fn failed_flush_stops_before_the_next_event_and_is_not_replayed() -> Result<(), RunError> {
        let mut batch = Batch::new();
        batch.push(Text("pending".into()), &mut |_| panic!("emitted too early"))?;
        let error = RunError {
            code: "disconnected".into(),
        };
        let result = batch.push(Discarded, &mut |event| {
            assert_eq!(event, Text("pending".into()));
            Err(error.clone())
        });
        assert_eq!(result, Err(error));
        batch.flush(&mut |_| panic!("duplicated failed event"))
    }
}
