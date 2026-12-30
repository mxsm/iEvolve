use std::time::{Duration, SystemTime};

use ievolve_core::ModelError;
use reqwest::header::HeaderMap;

/// A failed event inside a successful SSE response has only a provider code.
/// Keep unknown codes and response text out of errors, logs and user prompts.
pub(super) fn classify(status: u16, code: &str, headers: &HeaderMap) -> ModelError {
    let needs_user = |code: &str| ModelError::NeedsUser { code: code.into() };
    let reject = |code: &str, message: &str| ModelError::Rejected {
        code: code.into(),
        message: message.into(),
    };
    match code {
        "insufficient_quota"
        | "credit_balance_exhausted"
        | "billing_hard_limit_reached"
        | "spending_limit_reached"
        | "usage_limit_reached"
        | "organization_spend_limit_exceeded"
        | "project_spend_limit_exceeded"
        | "api_key_spend_limit_exceeded"
        | "organization_usage_limit_exceeded" => return needs_user(code),
        "content_filter" | "content_policy_violation" => {
            return reject(code, "The provider blocked the content.");
        }
        _ => {}
    }
    let status = match (status, code) {
        (200, "invalid_api_key") => 401,
        (200, "unsupported_country_region_territory") => 403,
        (200, "model_not_found") => 404,
        (200, "rate_limit_exceeded" | "rate_limit_error") => 429,
        (200, "server_error") => 500,
        (200, "overloaded" | "engine_overloaded" | "service_unavailable") => 503,
        _ => status,
    };
    match status {
        401 => needs_user("invalid_api_key"),
        402 => needs_user("insufficient_quota"),
        403 => needs_user("unsupported_country_region_territory"),
        404 => needs_user("model_not_found"),
        429 | 500 | 503 => {
            if headers
                .get_all("x-should-retry")
                .iter()
                .any(|v| v.as_bytes().eq_ignore_ascii_case(b"false"))
            {
                return reject("retry_disabled", "The provider requested no retry.");
            }
            ModelError::Busy {
                retry_after: retry_after(headers, SystemTime::now()),
            }
        }
        400 => reject(
            "invalid_request_error",
            "The provider rejected the request format.",
        ),
        _ => reject("request_failed", "The provider request failed."),
    }
}

fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let value = |name| headers.get(name)?.to_str().ok().map(str::trim);
    if let Some(ms) = value("retry-after-ms").and_then(|s| s.parse().ok()) {
        return Some(Duration::from_millis(ms));
    }
    let retry = value("retry-after")?;
    if let Ok(seconds) = retry.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(retry).ok()?;
    Some(date.duration_since(now).unwrap_or_default())
}

pub(super) fn delay(retry_after: Option<Duration>, attempt: u32) -> Duration {
    retry_after.unwrap_or_else(|| Duration::from_secs(1 << attempt.min(6)))
}

/// Only local, static text is safe to display as a status hint.
pub fn guidance(error: &ModelError) -> &'static str {
    match error {
        ModelError::Busy { .. } => {
            "The provider is rate-limiting requests or temporarily unavailable. You can cancel the wait."
        }
        ModelError::Interrupted => {
            "The partial reply was discarded. The provider may have billed it."
        }
        ModelError::NeedsUser { code } => match code.as_str() {
            "ollama_unavailable" => "Start Ollama on this computer and try again.",
            "model_unavailable" => "Install qwen3:1.7b in Ollama and try again.",
            "project_consent_required" => "Run ievolve egress allow openai in the project first.",
            "credential_unavailable" => {
                "Check the system credential store or import the key again."
            }
            "invalid_api_key" => "The API key is invalid. Check the key and import it again.",
            "unsupported_country_region_territory" => {
                "Access was denied. Check whether the provider supports your region."
            }
            "model_not_found" => {
                "This model is unavailable. Check the model name and project access."
            }
            "organization_spend_limit_exceeded" | "organization_usage_limit_exceeded" => {
                "Check the organization limits in OpenAI settings."
            }
            "project_spend_limit_exceeded" => {
                "Check the project spending limit in OpenAI settings."
            }
            "api_key_spend_limit_exceeded" => {
                "Check the API key spending limit in OpenAI settings."
            }
            _ => "Check available credit and spending limits in the provider's billing settings.",
        },
        ModelError::Rejected { code, .. } => match code.as_str() {
            "content_filter" | "content_policy_violation" => {
                "The provider blocked the response under its content policy."
            }
            "retry_disabled" => "The provider requested no retry.",
            "invalid_request_error" => {
                "The provider rejected the request. Check its format before trying again."
            }
            _ => "The request was rejected.",
        },
        ModelError::InvalidItem => "The conversation contains an invalid item.",
        ModelError::Replay(_) => "The replay failed.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn temporary_failures_honor_server_delay() {
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", HeaderValue::from_static("9"));
        headers.insert("retry-after-ms", HeaderValue::from_static("175"));
        for (status, code) in [
            (429, "rate_limit_exceeded"),
            (500, ""),
            (503, ""),
            (200, "server_error"),
            (200, "rate_limit_exceeded"),
        ] {
            assert_eq!(
                classify(status, code, &headers),
                ModelError::Busy {
                    retry_after: Some(Duration::from_millis(175)),
                }
            );
        }
    }

    #[test]
    fn explicit_stop_is_respected_even_with_retry_headers() {
        let mut headers = HeaderMap::new();
        headers.insert("x-should-retry", HeaderValue::from_static("false"));
        headers.insert("retry-after", HeaderValue::from_static("1"));
        for status in [429, 500, 503] {
            assert!(matches!(
                classify(status, "", &headers),
                ModelError::Rejected { .. }
            ));
        }
    }

    #[test]
    fn invalid_delays_fall_back_to_the_next_source() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        let mut headers = HeaderMap::new();
        headers.insert("retry-after-ms", HeaderValue::from_static("-1"));
        headers.insert("retry-after", HeaderValue::from_static("9"));
        assert_eq!(retry_after(&headers, now), Some(Duration::from_secs(9)));
        headers.insert(
            "retry-after",
            HeaderValue::from_static("Thu, 01 Jan 1970 00:00:14 GMT"),
        );
        assert_eq!(retry_after(&headers, now), Some(Duration::from_secs(4)));
        let later = now + Duration::from_secs(10);
        assert_eq!(retry_after(&headers, later), Some(Duration::ZERO));
        headers.insert("retry-after", HeaderValue::from_static("invalid"));
        assert_eq!(retry_after(&headers, now), None);
        assert_eq!(delay(None, 0), Duration::from_secs(1));
        assert_eq!(delay(None, 1), Duration::from_secs(2));
        assert_eq!(delay(None, 2), Duration::from_secs(4));
        assert_eq!(delay(Some(Duration::ZERO), 5), Duration::ZERO);
        assert_eq!(
            delay(Some(Duration::from_secs(100)), 2),
            Duration::from_secs(100)
        );
        assert!(delay(None, u32::MAX) >= delay(None, 2));
    }

    #[test]
    fn quota_and_configuration_errors_stop_with_specific_guidance() {
        for (status, code, hint) in [
            (429, "insufficient_quota", "billing"),
            (429, "billing_hard_limit_reached", "billing"),
            (429, "credit_balance_exhausted", "billing"),
            (429, "organization_spend_limit_exceeded", "organization"),
            (429, "project_spend_limit_exceeded", "project"),
            (429, "api_key_spend_limit_exceeded", "key"),
            (429, "organization_usage_limit_exceeded", "organization"),
            (200, "spending_limit_reached", "billing"),
            (401, "", "import"),
            (403, "", "region"),
            (404, "", "model"),
        ] {
            let err = classify(status, code, &HeaderMap::new());
            assert!(matches!(err, ModelError::NeedsUser { .. }));
            assert!(guidance(&err).contains(hint));
        }
        assert!(guidance(&ModelError::Interrupted).contains("billed"));
    }

    #[test]
    fn rejections_expose_only_recognized_reasons() {
        let secret = "untrusted-sensitive-error";
        for status in [200, 400, 418] {
            let err = classify(status, secret, &HeaderMap::new());
            assert!(matches!(err, ModelError::Rejected { .. }));
            assert!(!format!("{err:?} {}", guidance(&err)).contains(secret));
        }
        for reason in ["content_filter", "content_policy_violation"] {
            let err = classify(200, reason, &HeaderMap::new());
            assert!(matches!(err, ModelError::Rejected { code, .. } if code == reason));
        }
    }
}
