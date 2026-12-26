use std::collections::BTreeMap;

use ievolve_core::{ModelError, Usage};
use serde::{Deserialize, Serialize};

/// USD cents per million tokens, before the long-context adjustment.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rates {
    pub input_cents: u32,
    pub cached_cents: u32,
    pub output_cents: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PriceTable {
    pub as_of: String,
    pub models: BTreeMap<String, Rates>,
}

impl Default for PriceTable {
    fn default() -> Self {
        // Standard rates from https://developers.openai.com/api/docs/pricing
        let rates = |input_cents, cached_cents, output_cents| Rates {
            input_cents,
            cached_cents,
            output_cents,
        };
        Self {
            as_of: "2026-12-25".into(),
            models: BTreeMap::from([
                ("gpt-6.3-astra".into(), rates(800, 40, 4_000)),
                ("gpt-6.2-sol".into(), rates(200, 10, 1_000)),
                ("gpt-6.1-terra".into(), rates(100, 5, 500)),
                ("gpt-6-luna".into(), rates(10, 1, 50)),
            ]),
        }
    }
}

impl PriceTable {
    /// Estimated USD millionths for a single request, rounded up.
    pub fn estimate(&self, model: &str, usage: &Usage) -> Result<u64, ModelError> {
        let reject = |code: &str, message: &str| ModelError::Rejected {
            code: code.into(),
            message: message.into(),
        };
        let rates = self
            .models
            .get(model)
            .ok_or_else(|| reject("unknown_price", "No rates for the selected model"))?;
        if self.as_of.trim().is_empty()
            || rates.input_cents == 0
            || rates.cached_cents == 0
            || rates.output_cents == 0
        {
            return Err(reject("unknown_price", "Missing pricing date or rates"));
        }
        if usage.cached > usage.input || usage.reasoning > usage.output || usage.cache_write != 0 {
            return Err(reject(
                "invalid_usage",
                "Inconsistent or unsupported token counts",
            ));
        }

        // Reasoning is included in output. OpenAI does not bill cache writes separately.
        let input = u128::from(usage.input - usage.cached) * u128::from(rates.input_cents)
            + u128::from(usage.cached) * u128::from(rates.cached_cents);
        let output = u128::from(usage.output) * u128::from(rates.output_cents);
        // Keep half-cent rates exact through the 1.5x output surcharge. A u64 count
        // times a u32 rate fits in u128 even after including both multipliers.
        let total = if usage.input > 272_000 {
            4 * input + 3 * output
        } else {
            2 * (input + output)
        };
        u64::try_from(total.div_ceil(200)).map_err(|_| {
            reject(
                "price_overflow",
                "Estimated cost exceeds the supported range",
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOL: &str = "gpt-6.2-sol";

    #[test]
    fn dated_rates_count_cached_input_and_reasoning_once() {
        let prices = PriceTable::default();
        assert_eq!(prices.as_of, "2026-12-25");
        let usage = Usage {
            input: 20_000,
            cached: 10_000,
            output: 1_000,
            reasoning: 400,
            cache_write: 0,
        };
        for (model, micros) in [
            ("gpt-6.3-astra", 124_000),
            (SOL, 31_000),
            ("gpt-6.1-terra", 15_500),
            ("gpt-6-luna", 1_600),
        ] {
            assert_eq!(prices.estimate(model, &usage), Ok(micros), "{model}");
        }
    }

    #[test]
    fn long_context_surcharge_applies_to_the_whole_request_above_272k() {
        let prices = PriceTable::default();
        let mut usage = Usage {
            input: 272_000,
            cached: 1_000,
            output: 2,
            ..Usage::default()
        };
        assert_eq!(prices.estimate(SOL, &usage), Ok(542_120));
        usage.input += 1;
        assert_eq!(prices.estimate(SOL, &usage), Ok(1_084_234));
    }

    #[test]
    fn rounds_up_once_after_summing_fractional_microdollars() {
        let prices = PriceTable::default();
        let mut usage = Usage {
            input: 2,
            cached: 1,
            output: 1,
            ..Usage::default()
        };
        assert_eq!(prices.estimate("gpt-6-luna", &usage), Ok(1));
        usage.output += 1;
        assert_eq!(prices.estimate("gpt-6-luna", &usage), Ok(2));
        assert_eq!(prices.estimate(SOL, &Usage::default()), Ok(0));
    }

    #[test]
    fn override_replaces_rates_and_date() -> serde_json::Result<()> {
        let prices: PriceTable = serde_json::from_str(
            r#"{
            "as_of": "2027-01-02",
            "models": {
                "gpt-6.2-sol": { "input_cents": 100, "cached_cents": 25, "output_cents": 300 }
            }
        }"#,
        )?;
        assert_eq!(prices.as_of, "2027-01-02");
        let usage = Usage {
            input: 5,
            cached: 4,
            output: 2,
            ..Usage::default()
        };
        assert_eq!(prices.estimate(SOL, &usage), Ok(8));
        assert!(prices.estimate("gpt-6-luna", &usage).is_err());
        Ok(())
    }

    #[test]
    fn refuses_unknown_prices_inconsistent_usage_and_overflow() {
        let mut prices = PriceTable::default();
        assert!(prices.estimate("unknown", &Usage::default()).is_err());
        for usage in [
            Usage {
                cached: 1,
                ..Usage::default()
            },
            Usage {
                reasoning: 1,
                ..Usage::default()
            },
            Usage {
                cache_write: 1,
                ..Usage::default()
            },
            Usage {
                input: u64::MAX,
                output: u64::MAX,
                ..Usage::default()
            },
        ] {
            assert!(prices.estimate(SOL, &usage).is_err(), "{usage:?}");
        }
        prices.as_of.clear();
        assert!(prices.estimate(SOL, &Usage::default()).is_err());
    }

    #[test]
    fn refuses_zero_rates() {
        let mut prices = PriceTable::default();
        prices.models.insert(
            SOL.into(),
            Rates {
                input_cents: 0,
                cached_cents: 10,
                output_cents: 1_000,
            },
        );
        assert!(prices.estimate(SOL, &Usage::default()).is_err());
    }
}
