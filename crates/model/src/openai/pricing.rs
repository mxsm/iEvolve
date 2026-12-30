use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

use ievolve_core::{ModelError, Usage};
use serde::{Deserialize, Serialize};

/// Prices per million tokens. Preserve the existing OpenAI override format.
/// DeepSeek cache reads require thousandths of a dollar, below one cent.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Rates {
    OpenAi {
        input_cents: u32,
        cached_cents: u32,
        output_cents: u32,
    },
    DeepSeek {
        peak_input_mills: u32,
        peak_cached_mills: u32,
        peak_output_mills: u32,
    },
}

// Weekday peak windows are half-open UTC intervals. Use the higher rate
// on weekday public holidays as their calendar is not available offline.
fn peak(seconds: u64) -> bool {
    let weekday = (seconds / 86_400 + 3) % 7; // 1970-01-01 was Thursday.
    let hour = seconds / 3600 % 24;
    weekday < 5 && matches!(hour, 1..4 | 6..10)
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
        let rates = |input_cents, cached_cents, output_cents| Rates::OpenAi {
            input_cents,
            cached_cents,
            output_cents,
        };
        Self {
            as_of: "2026-12-30".into(),
            models: BTreeMap::from([
                ("gpt-6.3-astra".into(), rates(800, 40, 4_000)),
                ("gpt-6.2-sol".into(), rates(200, 10, 1_000)),
                ("gpt-6.1-terra".into(), rates(100, 5, 500)),
                ("gpt-6-luna".into(), rates(10, 1, 50)),
                // https://api-docs.deepseek.com/quick_start/pricing/
                (
                    super::deepseek::FLASH.into(),
                    Rates::DeepSeek {
                        peak_input_mills: 300,
                        peak_cached_mills: 6,
                        peak_output_mills: 1_200,
                    },
                ),
                (
                    super::deepseek::PRO.into(),
                    Rates::DeepSeek {
                        peak_input_mills: 1_320,
                        peak_cached_mills: 44,
                        peak_output_mills: 3_960,
                    },
                ),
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
        let peak = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(true, |d| peak(d.as_secs()));
        self.estimate_at(model, usage, peak)
    }

    /// Reserve every new attempt at the maximum rate regardless of clock changes.
    pub fn maximum(&self, model: &str, input: u64, output: u64) -> Result<u64, ModelError> {
        let usage = Usage {
            input,
            output,
            cache_write: if matches!(model, super::deepseek::FLASH | super::deepseek::PRO) {
                0
            } else {
                input
            },
            ..Usage::default()
        };
        self.estimate_at(model, &usage, true)
    }

    fn estimate_at(&self, model: &str, usage: &Usage, peak: bool) -> Result<u64, ModelError> {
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
        let unknown = || {
            reject(
                "unknown_price",
                "Missing or incompatible pricing date or rates",
            )
        };
        if self.as_of.trim().is_empty() {
            return Err(unknown());
        }
        let deepseek = matches!(model, super::deepseek::FLASH | super::deepseek::PRO);
        let (input_cents, cached_cents, output_cents) = match *rates {
            Rates::DeepSeek {
                peak_input_mills,
                peak_cached_mills,
                peak_output_mills,
            } if deepseek
                && ![peak_input_mills, peak_cached_mills, peak_output_mills].contains(&0) =>
            {
                if usage.cache_write != 0 {
                    return Err(reject("invalid_usage", "Unsupported cache write count"));
                }
                let total = u128::from(ordinary) * u128::from(peak_input_mills)
                    + u128::from(usage.cached) * u128::from(peak_cached_mills)
                    + u128::from(usage.output) * u128::from(peak_output_mills);
                return u64::try_from(total.div_ceil(if peak { 1_000 } else { 2_000 })).map_err(
                    |_| {
                        reject(
                            "price_overflow",
                            "Estimated cost exceeds the supported range",
                        )
                    },
                );
            }
            Rates::OpenAi {
                input_cents,
                cached_cents,
                output_cents,
            } if !deepseek && ![input_cents, cached_cents, output_cents].contains(&0) => {
                (input_cents, cached_cents, output_cents)
            }
            _ => return Err(unknown()),
        };
        // A 30-minute write replaces ordinary input at 1.25x its rate.
        // Keep quarter cents exact until the final conversion to microdollars.
        let input = (4 * u128::from(ordinary) + 5 * u128::from(usage.cache_write))
            * u128::from(input_cents)
            + 4 * u128::from(usage.cached) * u128::from(cached_cents);
        // Output includes reasoning. The long-context surcharge applies to all tokens.
        let output = 4 * u128::from(usage.output) * u128::from(output_cents);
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

    #[test]
    fn deepseek_peak_reservations_cover_both_windows_and_round_once() {
        use super::super::deepseek::{FLASH, PRO};
        let prices = PriceTable::default();
        let usage = Usage {
            input: 1_000_000,
            cached: 500_000,
            output: 10_000,
            reasoning: 9_000,
            ..Usage::default()
        };
        for (name, peak, maximum) in [(FLASH, 165_000, 312_000), (PRO, 721_600, 1_359_600)] {
            assert_eq!(prices.estimate_at(name, &usage, true), Ok(peak));
            assert_eq!(prices.estimate_at(name, &usage, false), Ok(peak / 2));
            assert_eq!(prices.maximum(name, usage.input, usage.output), Ok(maximum));
        }
        let cached = Usage {
            input: 1_000_000,
            cached: 1_000_000,
            ..Usage::default()
        };
        assert_eq!(prices.estimate_at(FLASH, &cached, false), Ok(3_000));
        assert_eq!(prices.estimate_at(PRO, &cached, true), Ok(44_000));
        assert_eq!(
            prices.estimate_at(
                FLASH,
                &Usage {
                    input: 1,
                    output: 1,
                    ..Usage::default()
                },
                false
            ),
            Ok(1)
        );
        assert!(
            prices
                .estimate_at(
                    PRO,
                    &Usage {
                        input: 1,
                        cache_write: 1,
                        ..Usage::default()
                    },
                    true
                )
                .is_err()
        );
        assert!(prices.maximum(PRO, u64::MAX, u64::MAX).is_err());
    }

    #[test]
    fn weekday_peaks_use_utc_and_exclude_weekends() {
        for hour in 0..24 {
            assert_eq!(peak(hour * 3600), matches!(hour,1..4|6..10));
            assert!(!peak(2 * 86400 + hour * 3600));
            assert!(!peak(3 * 86400 + hour * 3600));
        }
    }

    const SOL: &str = "gpt-6.2-sol";

    #[test]
    fn dated_rates_count_cached_input_and_reasoning_once() {
        let prices = PriceTable::default();
        assert_eq!(prices.as_of, "2026-12-30");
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
            Rates::OpenAi {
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
            Rates::OpenAi {
                input_cents: 0,
                cached_cents: 10,
                output_cents: 1_000,
            },
        );
        assert!(prices.estimate(SOL, &Usage::default()).is_err());
    }
}
