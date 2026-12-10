//! Cache lifetime estimates are provider-policy evidence, never server expiry
//! claims. Usage timestamps approximate access time; a turn's end does not.
use crate::display;
use crate::display_text::{Text, k, keyed_with};
use muster_proto::v1::CacheExpiry;
use serde_json::Value;

pub fn unknown(detail: Text) -> CacheExpiry {
    let (label, label_text) = display!(cache_ttl::UNKNOWN).split();
    let (detail, detail_text) = detail.split();
    CacheExpiry {
        label,
        detail,
        label_text,
        detail_text,
        ..Default::default()
    }
}

fn window(ts: u64, from: u64, until: u64, policy: Text) -> CacheExpiry {
    if ts == 0 {
        return unknown(display!(cache_ttl::NO_TIMESTAMP));
    }
    let (label, label_text) = ttl_label(from, until).split();
    let (detail, detail_text) =
        keyed_with(k::cache_ttl::WINDOW_DETAIL, &[], &[("policy", policy)]).split();
    CacheExpiry {
        from_unix: ts.saturating_add(from),
        until_unix: if until == 0 {
            0
        } else {
            ts.saturating_add(until)
        },
        label,
        detail,
        label_text,
        detail_text,
        ..Default::default()
    }
}

// Keep duration/range semantics in Shared Rust. Apps render this label as-is;
// neither a turn timestamp nor a cache hit percentage establishes a TTL.
fn ttl_label(from: u64, until: u64) -> Text {
    fn duration(seconds: u64) -> Text {
        if seconds % 3600 == 0 {
            display!(cache_ttl::HOURS, count = seconds / 3600)
        } else {
            display!(cache_ttl::MINUTES, count = seconds / 60)
        }
    }
    let from = duration(from);
    if until == 0 {
        keyed_with(k::cache_ttl::AT_LEAST, &[], &[("from", from)])
    } else if from == duration(until) {
        keyed_with(k::cache_ttl::EXACTLY, &[], &[("from", from)])
    } else {
        keyed_with(
            k::cache_ttl::RANGE,
            &[],
            &[("from", from), ("until", duration(until))],
        )
    }
}

pub fn codex(ts: u64, model: &str, retention: &str, cached: u64) -> CacheExpiry {
    if cached == 0 {
        return unknown(display!(cache_ttl::NO_EVIDENCE));
    }
    // Official policy snapshot 2026-10-01. Do not generalize to unknown models
    // or treat API policy as a server guarantee for a desktop subscription.
    if model.starts_with("gpt-6-")
        || model.starts_with("gpt-6.")
        || model == "gpt-6"
        || model.starts_with("gpt-5.6")
    {
        window(ts, 1800, 0, display!(cache_ttl::OPENAI_AT_LEAST))
    } else {
        match retention {
            "in_memory" => window(ts, 300, 600, display!(cache_ttl::IN_MEMORY)),
            "24h" => window(ts, 1800, 86400, display!(cache_ttl::EXTENDED)),
            _ if model == "gpt-5.5" || model.starts_with("gpt-5.5-") => {
                window(ts, 1800, 86400, display!(cache_ttl::OPENAI_TYPICAL))
            }
            _ => unknown(display!(cache_ttl::NOT_RECORDED)),
        }
    }
}

pub fn claude(ts: u64, usage: &Value, read: u64, write: u64) -> CacheExpiry {
    let five = usage["cache_creation"]["ephemeral_5m_input_tokens"]
        .as_u64()
        .unwrap_or(0);
    let hour = usage["cache_creation"]["ephemeral_1h_input_tokens"]
        .as_u64()
        .unwrap_or(0);
    if write > 0 && five.saturating_add(hour) == write {
        let (from, until) = if five == 0 {
            (3600, 3600)
        } else if hour == 0 {
            (300, 300)
        } else {
            (300, 3600)
        };
        window(ts, from, until, display!(cache_ttl::CLAUDE_RECORDED))
    } else if read > 0 || write > 0 {
        window(ts, 300, 3600, display!(cache_ttl::CLAUDE_UNIDENTIFIED))
    } else {
        unknown(display!(cache_ttl::NO_EVIDENCE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn visible_ttl_labels_keep_exact_range_lower_bound_and_unknown_distinct() {
        assert_eq!(
            window(100, 300, 300, Text::default()).label,
            "Estimated cache TTL: 5 min"
        );
        assert_eq!(
            window(100, 300, 3600, Text::default()).label,
            "Estimated cache TTL: 5 min–1 h"
        );
        assert_eq!(
            window(100, 1800, 0, Text::default()).label,
            "Estimated cache TTL: at least 30 min"
        );
        assert_eq!(
            window(0, 300, 300, Text::default()).label,
            "Cache TTL unknown"
        );
        assert_eq!(
            unknown(Text::plain("No evidence")).label,
            "Cache TTL unknown"
        );
    }

    #[test]
    fn claude_write_ttls_mixed_reads_and_missing_timestamps() {
        for (five, hour, from, until) in [(10, 0, 400, 400), (0, 10, 3700, 3700), (4, 6, 400, 3700)]
        {
            let usage = json!({"cache_creation":{"ephemeral_5m_input_tokens":five,"ephemeral_1h_input_tokens":hour}});
            let expiry = claude(100, &usage, 90, 10);
            assert_eq!((expiry.from_unix, expiry.until_unix), (from, until));
            assert_eq!(claude(0, &usage, 90, 10).from_unix, 0);
        }
        let read_only = claude(100, &json!({}), 90, 0);
        assert_eq!((read_only.from_unix, read_only.until_unix), (400, 3700));
        assert_eq!(claude(100, &json!({}), 0, 0).from_unix, 0);
    }

    #[test]
    fn codex_policy_is_model_specific_and_does_not_guess_from_hit_rate() {
        assert_eq!(codex(100, "gpt-6-astra", "", 90).from_unix, 1900);
        assert_eq!(codex(100, "gpt-6-astra", "", 0).from_unix, 0);
        assert_eq!(codex(100, "unknown", "", 90).from_unix, 0);
        let memory = codex(100, "gpt-5", "in_memory", 90);
        assert_eq!((memory.from_unix, memory.until_unix), (400, 700));
        let extended = codex(100, "gpt-5", "24h", 90);
        assert_eq!((extended.from_unix, extended.until_unix), (1900, 86500));
    }
}
