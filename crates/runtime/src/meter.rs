//! Each stream reserves its own attempts against one task balance.
use crate::Limits;
use crate::switching::wire_body;
#[cfg(test)]
use ievolve_core::Usage;
use ievolve_core::{AgentEvent, ModelError, ModelRequest, RunError};
use ievolve_model::openai::{PriceTable, Report};
#[cfg(feature = "learning")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) struct Meter {
    ledger: Arc<Mutex<Ledger>>,
    // Only this stream can settle its reservation. A dropped stream stays charged.
    pending: Option<Charge>,
    // The parent drains all receipts. Each child can also drain its own.
    child_receipts: Option<Vec<AgentEvent>>,
    deadline: Instant,
}

#[derive(Clone, Copy, Default)]
struct Charge {
    turns: u32,
    tokens: u64,
    usd_micros: u64,
}

struct Ledger {
    remaining: Limits,
    children: Option<(Limits, Instant)>,
    receipts: Vec<(AgentEvent, bool)>,
    #[cfg(feature = "learning")]
    trial: Option<TrialCharges>,
}

#[cfg(feature = "learning")]
struct TrialCharges {
    unsettled: u32,
    uncertain: Arc<AtomicBool>,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

impl Ledger {
    fn available(&self, child: bool, deadline: Instant) -> Result<Limits, RunError> {
        let mut available = self.remaining;
        if child {
            let (cap, _) = self.children.ok_or_else(|| error("meter_unavailable"))?;
            available.turns = available.turns.min(cap.turns);
            available.tokens = available.tokens.min(cap.tokens);
            available.usd_micros = available.usd_micros.min(cap.usd_micros);
        }
        // A partial second still has capacity. Never rebuild the absolute
        // deadline from this rounded value, including during repairs.
        let time = deadline.saturating_duration_since(Instant::now());
        available.seconds = time.as_secs() + u64::from(time.subsec_nanos() > 0);
        available.check()?;
        Ok(available)
    }

    // Adjust by the difference, never restore a snapshot taken before other
    // streams reserved or settled their requests.
    fn adjust(&mut self, child: bool, reserved: Charge, actual: Charge) {
        // A possibly billed failure never settles its reservation. A later
        // successful retry can clear only its own outstanding charge.
        #[cfg(feature = "learning")]
        if let Some(trial) = &mut self.trial {
            if reserved.usd_micros > 0 {
                trial.unsettled -= 1;
            } else if actual.usd_micros > 0 {
                trial.unsettled += 1;
            }
            trial
                .uncertain
                .store(trial.unsettled != 0, Ordering::Release);
        }
        let adjust = |balance: &mut Limits| {
            balance.turns = balance
                .turns
                .saturating_add(reserved.turns)
                .saturating_sub(actual.turns);
            balance.tokens = balance
                .tokens
                .saturating_add(reserved.tokens)
                .saturating_sub(actual.tokens);
            balance.usd_micros = balance
                .usd_micros
                .saturating_add(reserved.usd_micros)
                .saturating_sub(actual.usd_micros);
        };
        adjust(&mut self.remaining);
        if child && let Some((cap, _)) = &mut self.children {
            adjust(cap);
        }
    }
}

impl Meter {
    pub fn limited(limits: Limits) -> Self {
        let now = Instant::now();
        Self {
            ledger: Arc::new(Mutex::new(Ledger {
                remaining: limits,
                children: None,
                receipts: Vec::new(),
                #[cfg(feature = "learning")]
                trial: None,
            })),
            pending: None,
            child_receipts: None,
            deadline: now
                .checked_add(Duration::from_secs(limits.seconds))
                .unwrap_or(now),
        }
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    #[cfg(feature = "learning")]
    pub fn track_trial_charges(&self, uncertain: Arc<AtomicBool>) -> Result<(), RunError> {
        let mut ledger = self.ledger.lock().map_err(|_| error("meter_unavailable"))?;
        ledger.trial = Some(TrialCharges {
            unsettled: 0,
            uncertain,
        });
        Ok(())
    }

    pub fn child(&mut self) -> Result<Self, RunError> {
        if self.child_receipts.is_some() {
            return Err(error("nested_delegation"));
        }
        let mut ledger = self.ledger.lock().map_err(|_| error("meter_unavailable"))?;
        // Start a single wall-clock window on the first delegation. Parallel
        // work shares that window and every subsequent delegation reuses it.
        let now = Instant::now();
        let time = self.deadline.saturating_duration_since(now);
        let remaining = ledger.remaining;
        let (_, deadline) = *ledger.children.get_or_insert_with(|| {
            let cap = Limits {
                turns: remaining.turns - remaining.turns.div_ceil(4),
                tokens: remaining.tokens - remaining.tokens.div_ceil(4),
                usd_micros: remaining.usd_micros - remaining.usd_micros.div_ceil(4),
                seconds: remaining.seconds,
            };
            (cap, now + (time / 4) * 3)
        });
        ledger.available(true, deadline)?;
        Ok(Self {
            ledger: self.ledger.clone(),
            pending: None,
            child_receipts: Some(Vec::new()),
            deadline,
        })
    }

    pub fn remaining_limits(&self) -> Result<Limits, RunError> {
        self.ledger
            .lock()
            .map_err(|_| error("meter_unavailable"))?
            .available(self.child_receipts.is_some(), self.deadline)
    }

    pub fn reserve(
        &mut self,
        prices: &PriceTable,
        request: &ModelRequest,
    ) -> Result<(), ModelError> {
        let input = (wire_body(request)?.len() as u64).saturating_add(1024);
        if let Ok(profile) = crate::desktop_profile(&request.model)
            && input.saturating_add(u64::from(request.max_output_tokens)) > profile.context
        {
            return Err(ModelError::NeedsUser {
                code: "context_limit".into(),
            });
        }
        self.reserve_attempt(
            prices,
            &request.model,
            input,
            u64::from(request.max_output_tokens),
            0,
        )
    }

    pub fn reserve_search(&mut self) -> Result<(), ModelError> {
        // Low-context hosted search with headroom for provider-added input.
        self.reserve_attempt(
            &PriceTable::default(),
            ievolve_model::openai::DEFAULT_MODEL,
            131072,
            1024,
            ievolve_model::openai::SEARCH_FEE,
        )
    }

    fn reserve_attempt(
        &mut self,
        prices: &PriceTable,
        model: &str,
        input: u64,
        output: u64,
        fee: u64,
    ) -> Result<(), ModelError> {
        // If a previous attempt ended without any notice, keep its charge.
        self.pending = None;
        // One token per wire byte plus envelope overhead, the provider's
        // highest input rate and the full output limit including reasoning.
        let maximum = prices.maximum(model, input, output)?;
        let limit = |code: &str| ModelError::NeedsUser { code: code.into() };
        let charge = Charge {
            turns: 1,
            tokens: input
                .checked_add(output)
                .ok_or_else(|| limit("token_limit"))?,
            usd_micros: maximum
                .checked_add(fee)
                .ok_or_else(|| limit("cost_limit"))?,
        };
        let child = self.child_receipts.is_some();
        let mut ledger = self.ledger.lock().map_err(|_| limit("meter_unavailable"))?;
        let available = ledger
            .available(child, self.deadline)
            .map_err(|e| ModelError::NeedsUser { code: e.code })?;
        if charge.tokens > available.tokens {
            return Err(limit("token_limit"));
        }
        if charge.usd_micros > available.usd_micros {
            return Err(limit("cost_limit"));
        }
        ledger.adjust(child, Charge::default(), charge);
        self.pending = Some(charge);
        Ok(())
    }

    pub fn report(&mut self, notice: Report) {
        let Ok(mut ledger) = self.ledger.lock() else {
            // A poisoned ledger will reject every new reservation.
            return;
        };
        let child = self.child_receipts.is_some();
        match notice {
            Report::Failure {
                may_have_been_billed,
                ..
            } => {
                if let Some(held) = self.pending.take()
                    && !may_have_been_billed
                {
                    ledger.adjust(child, held, Charge::default());
                }
            }
            Report::Usage {
                usage, usd_micros, ..
            } => {
                let actual = Charge {
                    turns: 1,
                    tokens: usage.input.saturating_add(usage.output),
                    usd_micros,
                };
                ledger.adjust(child, self.pending.take().unwrap_or_default(), actual);
                let receipt = AgentEvent::Usage {
                    tokens: usage,
                    usd_micros: Some(usd_micros),
                };
                if let Some(receipts) = &mut self.child_receipts {
                    receipts.push(receipt.clone());
                }
                ledger.receipts.push((receipt, child));
            }
            _ => {}
        }
    }

    pub fn receipts(&mut self) -> Vec<AgentEvent> {
        if let Some(receipts) = &mut self.child_receipts {
            return std::mem::take(receipts);
        }
        self.task_receipts()
            .into_iter()
            .map(|(event, _)| event)
            .collect()
    }

    /// Preserve billing order and distinguish other streams from the parent's context.
    pub fn task_receipts(&self) -> Vec<(AgentEvent, bool)> {
        self.ledger
            .lock()
            .map(|mut ledger| std::mem::take(&mut ledger.receipts))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::Stop;
    use ievolve_model::openai::{DEFAULT_EFFORT, DEFAULT_MODEL};

    type Test = Result<(), Box<dyn std::error::Error>>;

    fn request() -> ModelRequest {
        ModelRequest {
            model: DEFAULT_MODEL.into(),
            effort: DEFAULT_EFFORT.into(),
            max_output_tokens: 2048,
            tools: [].into(),
            items: vec![],
        }
    }

    fn denied(code: &str) -> ModelError {
        ModelError::NeedsUser { code: code.into() }
    }

    fn failure(billed: bool) -> Report {
        Report::Failure {
            status: None,
            error: ModelError::Interrupted,
            may_have_been_billed: billed,
        }
    }

    #[test]
    fn concurrent_children_cannot_use_the_last_parent_turn() -> Test {
        let mut parent = Meter::limited(Limits {
            turns: 4,
            ..crate::DEFAULT_LIMITS
        });
        let workers = (0..4)
            .map(|_| parent.child())
            .collect::<Result<Vec<_>, _>>()?;
        let start = std::sync::Barrier::new(workers.len());
        let results = std::thread::scope(|scope| {
            let start = &start;
            let handles = workers
                .into_iter()
                .map(|mut child| {
                    scope.spawn(move || {
                        start.wait();
                        child.reserve(&PriceTable::default(), &request())
                    })
                })
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .map(|handle| handle.join().map_err(|_| "worker panicked"))
                .collect::<Result<Vec<_>, _>>()
        })?;
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 3);
        assert!(results.contains(&Err(denied("turn_limit"))));
        assert_eq!(parent.remaining_limits()?.turns, 1);
        parent.reserve(&PriceTable::default(), &request())?;
        Ok(())
    }

    #[test]
    fn settling_one_channel_never_refunds_another() -> Test {
        let prices = PriceTable::default();
        let initial = crate::DEFAULT_LIMITS;
        let mut parent = Meter::limited(initial);
        let mut first = parent.child()?;
        let mut second = parent.child()?;
        let mut third = parent.child()?;
        assert!(first.child().is_err());
        first.reserve(&prices, &request())?;
        let one = parent.remaining_limits()?;
        second.reserve(&prices, &request())?;
        third.reserve(&prices, &request())?;
        parent.reserve(&prices, &request())?;
        third.report(failure(true));
        second.report(failure(false));
        parent.report(failure(false));
        first.report(Report::Usage {
            usage: Usage {
                input: 12,
                output: 8,
                ..Default::default()
            },
            usd_micros: 32,
            stop: Stop::Complete,
        });
        let remaining = parent.remaining_limits()?;
        assert_eq!(remaining.turns, initial.turns - 2);
        assert_eq!(remaining.tokens, one.tokens - 20);
        assert_eq!(remaining.usd_micros, one.usd_micros - 32);
        let local = first.receipts();
        assert_eq!(local.len(), 1);
        assert_eq!(parent.receipts(), local);
        assert!(second.receipts().is_empty());
        assert!(parent.receipts().is_empty());
        Ok(())
    }

    #[test]
    fn child_caps_cover_tokens_money_and_one_wall_clock() -> Test {
        let limits = crate::DEFAULT_LIMITS;
        let mut parent = Meter::limited(limits);
        let mut first = parent.child()?;
        let allowance = first.remaining_limits()?;
        assert_eq!(allowance.tokens, limits.tokens * 3 / 4);
        assert_eq!(allowance.usd_micros, limits.usd_micros * 3 / 4);
        let now = Instant::now();
        assert!(first.deadline() <= now + (parent.deadline() - now) / 4 * 3);
        first.reserve(&PriceTable::default(), &request())?;
        first.report(failure(true));
        let second = parent.child()?;
        assert_eq!(first.deadline(), second.deadline());
        assert!(second.remaining_limits()?.tokens < allowance.tokens);
        assert!(second.remaining_limits()?.usd_micros < allowance.usd_micros);
        for (limits, code) in [
            (
                Limits {
                    tokens: 4000,
                    ..limits
                },
                "token_limit",
            ),
            (
                Limits {
                    usd_micros: 12000,
                    ..limits
                },
                "cost_limit",
            ),
        ] {
            let mut parent = Meter::limited(limits);
            let mut child = parent.child()?;
            assert_eq!(
                child.reserve(&PriceTable::default(), &request()),
                Err(denied(code))
            );
            parent.reserve(&PriceTable::default(), &request())?;
        }
        Ok(())
    }

    #[test]
    fn reserve_hosted_search_including_the_call_fee_and_retrieved_context() -> Test {
        let mut m = Meter::limited(Limits {
            usd_micros: 10000,
            ..crate::DEFAULT_LIMITS
        });
        assert_eq!(m.reserve_search(), Err(denied("cost_limit")));
        let mut m = Meter::limited(crate::DEFAULT_LIMITS);
        m.reserve_search()?;
        assert!(m.remaining_limits()?.tokens < crate::DEFAULT_LIMITS.tokens - 100000);
        m.report(Report::Usage {
            usage: Usage {
                input: 50,
                output: 10,
                ..Usage::default()
            },
            usd_micros: 10100,
            stop: Stop::Complete,
        });
        assert_eq!(
            m.remaining_limits()?.usd_micros,
            crate::DEFAULT_LIMITS.usd_micros - 10100
        );
        Ok(())
    }
    #[test]
    fn native_limits_cover_the_actual_body_and_every_retry() -> Test {
        for name in ["deepseek-flash", "deepseek-v4-pro", "gpt-6.3-astra"] {
            let mut req = request();
            req.model = name.into();
            req.effort = "max".into();
            req.items
                .push(ievolve_model::encode(ievolve_core::NewInput::Guidance(
                    "测试".into(),
                ))?);
            let bytes = wire_body(&req)?;
            let expected = if name.starts_with("deepseek-") {
                ievolve_model::openai::deepseek::body(&req)?
            } else {
                ievolve_model::openai::response_body(&req)?
            };
            assert_eq!(bytes, expected);
            let mut prices = PriceTable::default();
            let amount = prices.maximum(
                name,
                bytes.len() as u64 + 1024,
                u64::from(req.max_output_tokens),
            )?;
            let mut zero = Meter::limited(Limits {
                usd_micros: 0,
                ..crate::DEFAULT_LIMITS
            });
            assert_eq!(zero.reserve(&prices, &req), Err(denied("cost_limit")));
            let mut one = Meter::limited(Limits {
                usd_micros: amount,
                ..crate::DEFAULT_LIMITS
            });
            one.reserve(&prices, &req)?;
            one.report(failure(false));
            one.reserve(&prices, &req)?;
            one.report(failure(true));
            assert!(
                one.remaining_limits()
                    .is_err_and(|e| e.code == "cost_limit")
            );
            assert_eq!(one.reserve(&prices, &req), Err(denied("cost_limit")));
            let mut fresh = Meter::limited(crate::DEFAULT_LIMITS);
            prices.models.remove(name);
            assert!(
                matches!(fresh.reserve(&prices,&req),Err(ModelError::Rejected{code,..}) if code=="unknown_price")
            );
            req.max_output_tokens = u32::MAX;
            assert_eq!(
                fresh.reserve(&PriceTable::default(), &req),
                Err(denied("context_limit"))
            );
            assert_eq!(
                fresh.remaining_limits()?.usd_micros,
                crate::DEFAULT_LIMITS.usd_micros
            );
        }
        Ok(())
    }

    #[test]
    fn all_limits_are_checked_before_each_attempt() -> Test {
        for (turns, tokens, seconds, usd_micros, code) in [
            (0, 10000, 30, 50000, "turn_limit"),
            (1, 10000, 0, 50000, "time_limit"),
            (1, 1, 30, 50000, "token_limit"),
            (1, 10000, 30, 1, "cost_limit"),
        ] {
            let limits = Limits {
                turns,
                tokens,
                seconds,
                usd_micros,
            };
            let mut meter = Meter::limited(limits);
            assert_eq!(
                meter.reserve(&PriceTable::default(), &request()),
                Err(denied(code))
            );
            // Rejecting an attempt must not consume a partial reservation.
            if turns > 0 && seconds > 0 {
                let remaining = meter.remaining_limits()?;
                assert_eq!(
                    (remaining.turns, remaining.tokens, remaining.usd_micros),
                    (turns, tokens, usd_micros)
                );
            }
        }
        Ok(())
    }

    #[test]
    fn unbilled_failures_release_reservations_but_lost_responses_do_not() -> Test {
        let prices = PriceTable::default();
        let request = request();
        let tokens =
            wire_body(&request)?.len() as u64 + 1024 + u64::from(request.max_output_tokens);
        let limits = Limits {
            tokens: tokens + 1,
            turns: 3,
            ..crate::DEFAULT_LIMITS
        };
        let mut meter = Meter::limited(limits);
        meter.reserve(&prices, &request)?;
        meter.report(failure(false));
        let restored = meter.remaining_limits()?;
        assert_eq!(restored.tokens, limits.tokens);
        assert_eq!(restored.usd_micros, limits.usd_micros);
        assert_eq!(restored.turns, limits.turns);
        meter.reserve(&prices, &request)?;
        meter.report(failure(true));
        let charged = meter.remaining_limits()?;
        assert_eq!(charged.tokens, 1);
        assert_eq!(charged.turns, 2);
        assert!(charged.usd_micros < restored.usd_micros);
        assert_eq!(meter.reserve(&prices, &request), Err(denied("token_limit")));
        assert!(meter.receipts().is_empty());
        Ok(())
    }

    #[cfg(feature = "learning")]
    #[test]
    fn trial_charges_remain_uncertain_if_a_stream_ends_without_a_report() -> Test {
        let mut meter = Meter::limited(crate::DEFAULT_LIMITS);
        let uncertain = Arc::new(AtomicBool::new(false));
        meter.track_trial_charges(uncertain.clone())?;
        let prices = PriceTable::default();
        let request = request();
        meter.reserve(&prices, &request)?;
        assert!(uncertain.load(Ordering::Acquire));
        meter.report(failure(false));
        assert!(!uncertain.load(Ordering::Acquire));

        meter.reserve(&prices, &request)?;
        // The first stream disappears without a failure or usage event.
        meter.reserve(&prices, &request)?;
        meter.report(Report::Usage {
            usage: Usage::default(),
            usd_micros: 12,
            stop: Stop::Complete,
        });
        assert!(uncertain.load(Ordering::Acquire));
        assert_eq!(meter.receipts().len(), 1);
        Ok(())
    }

    #[test]
    fn output_limit_retry_and_repair_share_every_receipt_and_one_deadline() -> Test {
        let limits = Limits {
            turns: 3,
            seconds: 60,
            ..crate::DEFAULT_LIMITS
        };
        let mut meter = Meter::limited(limits);
        let mut request = request();
        let prices = PriceTable::default();
        let deadline = meter.deadline();
        let usage = Usage {
            input: 50,
            cached: 12,
            cache_write: 6,
            output: 25,
            reasoning: 10,
        };
        for stop in [Stop::OutputLimit, Stop::Complete] {
            meter.reserve(&prices, &request)?;
            meter.report(Report::Usage {
                usage,
                usd_micros: 123,
                stop,
            });
            request.max_output_tokens *= 2;
        }
        let remaining = meter.remaining_limits()?;
        assert_eq!(remaining.turns, 1);
        assert_eq!(remaining.tokens, limits.tokens - 150);
        assert_eq!(remaining.usd_micros, limits.usd_micros - 246);
        assert_eq!(meter.deadline(), deadline);
        assert_eq!(
            meter.receipts(),
            vec![
                AgentEvent::Usage {
                    tokens: usage,
                    usd_micros: Some(123)
                };
                2
            ]
        );
        assert!(meter.receipts().is_empty());
        meter.reserve(&prices, &request)?;
        meter.report(Report::Usage {
            usage,
            usd_micros: 123,
            stop: Stop::Complete,
        });
        assert_eq!(meter.reserve(&prices, &request), Err(denied("turn_limit")));
        Ok(())
    }

    #[test]
    fn retry_never_resets_or_refunds_the_wall_clock() -> Test {
        let mut meter = Meter::limited(crate::DEFAULT_LIMITS);
        let prices = PriceTable::default();
        meter.reserve(&prices, &request())?;
        // Move only this meter's deadline. No sleeping or system clock changes.
        meter.deadline = Instant::now() + Duration::from_millis(500);
        meter.report(failure(false));
        assert_eq!(meter.remaining_limits()?.seconds, 1);
        meter.deadline = Instant::now();
        assert_eq!(
            meter.reserve(&prices, &request()),
            Err(denied("time_limit"))
        );
        assert!(matches!(meter.remaining_limits(), Err(e) if e.code == "time_limit"));
        Ok(())
    }
}
