//! The turn price catalog (ADR 0210, ADR 0390). The crate bundles a dated
//! snapshot; a desktop daemon may install the CC Switch pricing data once a day, so new models and changed rates reach
//! installed builds without a release. Estimates read whichever is current.

use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, RwLock};

/// CC Switch publishes the base USD/million rates as a data array.
/// Fetch only as text. No upstream source is compiled or executed.
pub const CC_SWITCH_URL: &str =
    "https://raw.githubusercontent.com/farion1231/cc-switch/main/src-tauri/src/database/schema.rs";

/// Accept the complete six-string seed table or reject the refresh. Preserve
/// bundled context tiers and speed multipliers which are absent upstream.
pub fn cc_switch(source: &str, date: &str) -> Result<(String, String), String> {
    let table = source
        .split_once("fn seed_model_pricing(")
        .and_then(|(_, s)| s.split_once("let pricing_data = ["))
        .and_then(|(_, s)| s.split_once("];"))
        .ok_or("CC Switch price table missing")?
        .0;
    let data = table
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let row = regex::Regex::new(r#"^\s*\(\s*"([a-zA-Z0-9_./:+-]{1,160})",\s*"[^"\n]+",\s*"([0-9.]+)",\s*"([0-9.]+)",\s*"([0-9.]+)",\s*"([0-9.]+)",?\s*\),"#).unwrap();
    let mut rest = data.trim();
    let mut prices = serde_json::Map::new();
    while !rest.is_empty() {
        let fields = row.captures(rest).ok_or("unexpected CC Switch price row")?;
        let model = &fields[1];
        let mut entry = BUNDLED
            .prices
            .get(model)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"cost":{}}));
        for (index, key) in ["input", "output", "cache_read", "cache_write"]
            .iter()
            .enumerate()
        {
            let value = fields[index + 2]
                .parse::<f64>()
                .map_err(|_| "invalid CC Switch amount")?;
            entry["cost"][*key] = Value::from(value);
        }
        rates(&entry["cost"], true)?;
        if prices.insert(model.to_owned(), entry).is_some() {
            return Err("duplicate CC Switch model".into());
        }
        rest = rest[fields.get(0).unwrap().end()..].trim_start();
    }
    if !["gpt-", "claude-"]
        .iter()
        .all(|prefix| prices.keys().any(|id| id.starts_with(prefix)))
    {
        return Err("CC Switch price table missing provider".into());
    }
    let prices = Value::Object(prices);
    let raw = prices.to_string();
    let mut tiers: Value = serde_json::from_str(include_str!("usage-price-tiers.json")).unwrap();
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(BUNDLED.tiers.revision.as_bytes());
    digest.update(raw.as_bytes());
    tiers["revision"] = Value::String(format!("cc-switch-{:x}", digest.finalize()));
    tiers["date"] = Value::String(date.into());
    let tiers = tiers.to_string();
    build(&raw, &tiers, "")?.ok_or("outdated CC Switch table")?;
    Ok((raw, tiers))
}

/// Rates are USD per million tokens; anything above this is not a price.
const MAX_RATE: f64 = 10_000.0;

#[derive(serde::Deserialize, Clone)]
pub(crate) struct Tiers {
    pub revision: String,
    pub date: String,
    pub speeds: HashMap<String, SpeedRates>,
}

#[derive(serde::Deserialize, Clone)]
pub(crate) struct SpeedRates {
    pub exact: HashMap<String, f64>,
    pub normalized_prefix: HashMap<String, f64>,
}

pub(crate) struct Catalog {
    pub prices: Value,
    pub tiers: Tiers,
}

static BUNDLED: LazyLock<Arc<Catalog>> = LazyLock::new(|| {
    Arc::new(Catalog {
        prices: serde_json::from_str(include_str!("usage-prices.json")).expect("price snapshot"),
        tiers: serde_json::from_str(include_str!("usage-price-tiers.json")).expect("price tiers"),
    })
});

static CURRENT: LazyLock<RwLock<Arc<Catalog>>> = LazyLock::new(|| RwLock::new(BUNDLED.clone()));

pub(crate) fn current() -> Arc<Catalog> {
    CURRENT.read().unwrap().clone()
}

/// The revision the current estimates use; caches of priced projections
/// include it.
pub fn revision() -> String {
    current().tiers.revision.clone()
}

/// The date of the current catalog, shown beside every estimate.
pub fn date() -> String {
    current().tiers.date.clone()
}

/// Checks a downloaded pair of tables and, when they differ from the catalog
/// in use and are not older than the bundled one, prices from them. Models the
/// download lacks keep their bundled rates. Returns whether the catalog
/// changed.
pub fn install(prices: &str, tiers: &str) -> Result<bool, String> {
    let Some(catalog) = build(prices, tiers, &current().tiers.revision)? else {
        return Ok(false);
    };
    *CURRENT.write().unwrap() = Arc::new(catalog);
    Ok(true)
}

/// The catalog a download makes, or `None` when it is the one in use or older
/// than the bundled one.
fn build(prices: &str, tiers: &str, in_use: &str) -> Result<Option<Catalog>, String> {
    let tiers: Tiers = serde_json::from_str(tiers).map_err(|e| format!("price tiers: {e}"))?;
    let prices: Value = serde_json::from_str(prices).map_err(|e| format!("prices: {e}"))?;
    validate(&prices, &tiers)?;
    // Dates are ISO days, so they order as strings.
    if tiers.date < BUNDLED.tiers.date || tiers.revision == in_use {
        return Ok(None);
    }
    let mut merged = BUNDLED.prices.clone();
    let table = merged
        .as_object_mut()
        .expect("bundled prices are an object");
    for (model, entry) in prices.as_object().into_iter().flatten() {
        table.insert(model.clone(), entry.clone());
    }
    Ok(Some(Catalog {
        prices: merged,
        tiers,
    }))
}

fn validate(prices: &Value, tiers: &Tiers) -> Result<(), String> {
    let table = prices.as_object().ok_or("prices are not an object")?;
    // A truncated or replaced file must not shrink the catalog's coverage.
    let floor = BUNDLED.prices.as_object().map_or(0, |t| t.len()) / 2;
    if table.len() < floor {
        return Err(format!("{} models, expected at least {floor}", table.len()));
    }
    for (model, entry) in table {
        rates(&entry["cost"], true).map_err(|e| format!("{model}: {e}"))?;
        for tier in entry["cost"]["tiers"].as_array().into_iter().flatten() {
            if tier["tier"]["size"].as_u64().is_none() {
                return Err(format!("{model}: tier without a size"));
            }
            rates(tier, false).map_err(|e| format!("{model} tier: {e}"))?;
        }
    }
    let day = tiers.date.as_bytes();
    let iso = day.len() == 10
        && day.iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    if !iso || tiers.revision.is_empty() {
        return Err(format!("price tiers dated {:?}", tiers.date));
    }
    for (speed, rates) in &tiers.speeds {
        for rate in rates.exact.values().chain(rates.normalized_prefix.values()) {
            if !(rate.is_finite() && *rate > 0.0 && *rate <= 100.0) {
                return Err(format!("{speed} multiplier {rate}"));
            }
        }
    }
    Ok(())
}

/// The rates of one entry or tier: finite, non-negative and plausible. A base
/// entry must at least price input and output.
fn rates(cost: &Value, base: bool) -> Result<(), String> {
    let cost = cost.as_object().ok_or("no cost")?;
    for key in ["input", "output", "cache_read", "cache_write"] {
        match cost.get(key) {
            None if base && matches!(key, "input" | "output") => {
                return Err(format!("no {key} rate"));
            }
            None => {}
            Some(rate) => match rate.as_f64() {
                Some(rate) if rate.is_finite() && (0.0..=MAX_RATE).contains(&rate) => {}
                _ => return Err(format!("{key} rate {rate}")),
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiers(revision: &str, date: &str) -> String {
        serde_json::json!({
            "revision": revision,
            "date": date,
            "speeds": {"fast": {"exact": {"fixture-model": 2.0}, "normalized_prefix": {}}},
        })
        .to_string()
    }

    fn prices(extra: Value) -> String {
        let mut table = BUNDLED.prices.clone();
        for (model, entry) in extra.as_object().unwrap() {
            table[model] = entry.clone();
        }
        table.to_string()
    }

    fn none() -> Value {
        Value::Object(Default::default())
    }

    #[test]
    fn a_newer_download_adds_models_and_keeps_bundled_ones() {
        let added = serde_json::json!({
            "claude-fixture-9": {"cost": {"input": 1, "output": 2, "cache_read": 0.1, "cache_write": 1.25}}
        });
        let catalog = build(
            &prices(added),
            &tiers("fixture-rev", "2999-01-01"),
            "bundled",
        )
        .unwrap()
        .unwrap();
        assert_eq!(catalog.tiers.revision, "fixture-rev");
        assert_eq!(catalog.tiers.date, "2999-01-01");
        assert_eq!(catalog.prices["claude-fixture-9"]["cost"]["output"], 2);
        for model in BUNDLED.prices.as_object().unwrap().keys() {
            assert!(catalog.prices.get(model).is_some(), "{model} kept");
        }
        // The revision in use already: nothing to install.
        let again = build(
            &prices(none()),
            &tiers("fixture-rev", "2999-01-01"),
            "fixture-rev",
        );
        assert!(again.unwrap().is_none());
    }

    #[test]
    fn older_or_implausible_downloads_are_not_installed() {
        let old = build(&prices(none()), &tiers("old-rev", "2000-01-01"), "bundled");
        assert!(old.unwrap().is_none());
        for bad in [
            serde_json::json!({"claude-fixture": {"cost": {"input": -1, "output": 2}}}),
            serde_json::json!({"claude-fixture": {"cost": {"input": 1}}}),
            serde_json::json!({"claude-fixture": {"cost": {"input": 1, "output": 1e9}}}),
            serde_json::json!({"claude-fixture": {"cost": {"input": 1, "output": 2, "tiers": [{"input": 2}]}}}),
        ] {
            assert!(build(&prices(bad), &tiers("bad-rev", "2999-01-01"), "bundled").is_err());
        }
        let small = r#"{"claude-fixture": {"cost": {"input": 1, "output": 2}}}"#;
        assert!(build(small, &tiers("small-rev", "2999-01-01"), "bundled").is_err());
        assert!(build(&prices(none()), &tiers("bad-date", "tomorrow"), "bundled").is_err());
        assert!(build(&prices(none()), "{}", "bundled").is_err());
    }

    #[test]
    fn cc_switch_seed_is_strict_and_preserves_other_models() {
        let mut data = "fn seed_model_pricing(conn) { let pricing_data = [\n".to_owned();
        for id in (0..120)
            .map(|i| format!("gpt-demo-{i}"))
            .chain(["claude-example".into()])
        {
            data.push_str(&format!(r#"("{id}", "Demo", "2", "4", "0.2", "2.50"),"#));
        }
        data.push_str("];");
        let (prices, tiers) = cc_switch(&data, "2099-01-01").unwrap();
        let catalog = build(&prices, &tiers, "").unwrap().unwrap();
        assert_eq!(catalog.prices["claude-example"]["cost"]["cache_read"], 0.2);
        assert_eq!(catalog.prices["gpt-demo-0"]["cost"]["cache_write"], 2.5);
        assert!(catalog.prices["claude-3-7-sonnet-20250219"].is_object());
        assert!(cc_switch(&data.replace("2.50", "999999"), "2099-01-01").is_err());
        assert!(cc_switch(&data.replace("2.50", "nan"), "2099-01-01").is_err());
        assert!(cc_switch(data.trim_end_matches("];"), "2099-01-01").is_err());
        assert!(cc_switch(&data.replace("gpt-demo-1\"", "gpt-demo-2\""), "2099-01-01").is_err());
    }

    #[test]
    fn the_bundled_tables_pass_the_download_checks() {
        validate(&BUNDLED.prices, &BUNDLED.tiers).unwrap();
    }
}
