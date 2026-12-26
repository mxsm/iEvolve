//! A run has one serial model stream. Reserve again on *every* transport attempt.
use crate::Limits;
use crate::switching::wire_body;
use ievolve_core::{AgentEvent, ModelError, ModelRequest, RunError, Usage};
use ievolve_model::openai::{PriceTable, Report};
use std::time::{Duration, Instant};

pub(crate) struct Meter {
    remaining: Limits,
    // Restore these balances only for a confirmed receipt or unbilled failure.
    before_attempt: Option<Limits>,
    receipts: Vec<AgentEvent>,
    deadline: Instant,
}

impl Meter {
    pub fn limited(limits: Limits) -> Self {
        let now = Instant::now();
        Self {
            remaining: limits,
            before_attempt: None,
            receipts: Vec::new(),
            deadline: now
                .checked_add(Duration::from_secs(limits.seconds))
                .unwrap_or(now),
        }
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn remaining_limits(&self) -> Result<Limits, RunError> {
        // A partial second still has capacity. Never rebuild the absolute
        // deadline from this rounded value, including during repairs.
        let time = self.deadline.saturating_duration_since(Instant::now());
        let limits = Limits {
            seconds: time.as_secs() + u64::from(time.subsec_nanos() > 0),
            ..self.remaining
        };
        limits.check()?;
        Ok(limits)
    }

    pub fn reserve(
        &mut self,
        prices: &PriceTable,
        request: &ModelRequest,
    ) -> Result<(), ModelError> {
        let input = (wire_body(request)?.len() as u64).saturating_add(1024);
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
        self.before_attempt = None;
        let available = self
            .remaining_limits()
            .map_err(|e| ModelError::NeedsUser { code: e.code })?;
        // Budget for one token per UTF-8 byte, envelope overhead, all input
        // written to cache, and the full output limit (including reasoning).
        let maximum = prices.estimate(
            model,
            &Usage {
                input,
                cache_write: input,
                output,
                ..Usage::default()
            },
        )?;
        let limit = |code: &str| ModelError::NeedsUser { code: code.into() };
        let tokens = available
            .tokens
            .checked_sub(input)
            .and_then(|left| left.checked_sub(output))
            .ok_or_else(|| limit("token_limit"))?;
        let usd_micros = available
            .usd_micros
            .checked_sub(maximum.saturating_add(fee))
            .ok_or_else(|| limit("cost_limit"))?;
        if Instant::now() >= self.deadline {
            return Err(limit("time_limit"));
        }
        self.before_attempt = Some(available);
        self.remaining = Limits {
            tokens,
            usd_micros,
            turns: available.turns - 1,
            ..available
        };
        Ok(())
    }

    pub fn report(&mut self, notice: Report) {
        match notice {
            Report::Failure {
                may_have_been_billed,
                ..
            } => {
                if let Some(before) = self.before_attempt.take()
                    && !may_have_been_billed
                {
                    self.remaining = before;
                }
            }
            Report::Usage {
                usage, usd_micros, ..
            } => {
                let before = self.before_attempt.take().unwrap_or(self.remaining);
                self.remaining = Limits {
                    turns: before.turns.saturating_sub(1),
                    tokens: before
                        .tokens
                        .saturating_sub(usage.input)
                        .saturating_sub(usage.output),
                    usd_micros: before.usd_micros.saturating_sub(usd_micros),
                    ..before
                };
                self.receipts.push(AgentEvent::Usage {
                    tokens: usage,
                    usd_micros: Some(usd_micros),
                });
            }
            _ => {}
        }
    }

    pub fn receipts(&mut self) -> Vec<AgentEvent> {
        std::mem::take(&mut self.receipts)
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
