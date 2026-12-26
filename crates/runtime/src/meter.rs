//! A run has one serial model stream. Reserve again on *every* transport attempt.
use ievolve_core::{AgentEvent, ModelError, ModelRequest, Usage};
use ievolve_model::openai::{PriceTable, Report, response_body};

pub(crate) struct Meter {
    remaining: u64,
    pending: u64,
    receipts: Vec<AgentEvent>,
}

impl Meter {
    pub fn new(remaining: u64) -> Self {
        Self {
            remaining,
            pending: 0,
            receipts: Vec::new(),
        }
    }

    pub fn reserve(
        &mut self,
        prices: &PriceTable,
        request: &ModelRequest,
    ) -> Result<(), ModelError> {
        // Budget for one token per UTF-8 byte, envelope overhead, all input
        // written to cache, and the full output limit (including reasoning).
        let input = (response_body(request)?.len() as u64).saturating_add(1024);
        let maximum = prices.estimate(
            &request.model,
            &Usage {
                input,
                cache_write: input,
                output: u64::from(request.max_output_tokens),
                ..Usage::default()
            },
        )?;
        self.remaining =
            self.remaining
                .checked_sub(maximum)
                .ok_or_else(|| ModelError::NeedsUser {
                    code: "cost_limit".into(),
                })?;
        self.pending = maximum;
        Ok(())
    }

    pub fn report(&mut self, notice: Report) {
        match notice {
            Report::Failure {
                may_have_been_billed,
                ..
            } => {
                let reserved = std::mem::take(&mut self.pending);
                if !may_have_been_billed {
                    self.remaining += reserved;
                }
            }
            Report::Usage {
                usage, usd_micros, ..
            } => {
                self.remaining =
                    (self.remaining + std::mem::take(&mut self.pending)).saturating_sub(usd_micros);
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
