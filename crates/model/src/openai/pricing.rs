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

pub(super) fn ordinary_input(usage: &Usage) -> Option<u64> {
    usage
        .input
        .checked_sub(usage.cached.checked_add(usage.cache_write)?)
}

impl PriceTable {
    /// Estimated USD millionths for a single request, rounded up.
    pub fn estimate(&self, model: &str, usage: &Usage) -> Result<u64, ModelError> {
        let reject = |code: &str, message: &str| ModelError::Rejected {
            code: code.into(),
            message: message.into(),
        };
        let Some(ordinary) = ordinary_input(usage).filter(|_| usage.reasoning <= usage.output)
        else {
            return Err(reject(
                "invalid_usage",
                "Inconsistent or unsupported token counts",
            ));
        };
        if model == super::LOCAL_MODEL {
            return Ok(0);
        }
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
        // A 30-minute write replaces ordinary input at 1.25x its rate.
        // Keep quarter cents exact until the final conversion to microdollars.
        let input = (4 * u128::from(ordinary) + 5 * u128::from(usage.cache_write))
            * u128::from(rates.input_cents)
            + 4 * u128::from(usage.cached) * u128::from(rates.cached_cents);
        // Output includes reasoning. The long-context surcharge applies to all tokens.
        let output = 4 * u128::from(usage.output) * u128::from(rates.output_cents);
        let total = if usage.input > 272_000 {
            2 * input + 3 * output / 2
        } else {
            input + output
        };
        u64::try_from(total.div_ceil(400)).map_err(|_| {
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
    fn cache_writes_replace_ordinary_input_at_the_default_retention_rate() {
        let prices = PriceTable::default();
        let usage = Usage {
            input: 12_000,
            cached: 4_000,
            cache_write: 7_000,
            output: 1,
            reasoning: 1,
        };
        // 1,000 ordinary inputs, 4,000 reads, 7,000 writes, one output.
        assert_eq!(prices.estimate(SOL, &usage), Ok(19_910));
        let long = Usage {
            input: 272_001,
            cached: 1_000,
            cache_write: 3,
            output: 2,
            ..Usage::default()
        };
        assert_eq!(prices.estimate(SOL, &long), Ok(1_084_237));
    }

    #[test]
    fn cache_write_fraction_is_preserved_until_final_rounding() {
        let mut prices = PriceTable::default();
        prices.models.insert(
            SOL.into(),
            Rates {
                input_cents: 1,
                cached_cents: 1,
                output_cents: 1,
            },
        );
        for (count, micros) in [(80, 1), (81, 2)] {
            let usage = Usage {
                input: count,
                cache_write: count,
                ..Usage::default()
            };
            assert_eq!(prices.estimate(SOL, &usage), Ok(micros));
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
                input: 10,
                cached: 9,
                cache_write: 2,
                ..Usage::default()
            },
            Usage {
                input: u64::MAX,
                cached: u64::MAX,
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
