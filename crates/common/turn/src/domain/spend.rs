//! What this session has spent, by model.
//!
//! Subscription models (Claude Max, ChatGPT, Antigravity) cost nothing per turn, so only
//! their tokens are counted. Models billed per token or from credits are "paid". A price is
//! never guessed: dollars show only for models listed in the price file
//! (`<state>/prices.txt`, lines of `model in cached out` in USD per million tokens), and
//! a paid model without a price counts tokens only.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use kael_backend::{ProviderId, Usage};
use kael_shared::Measurement;
use kael_providers::domain::funding::{Fundings, Funding};

const PRICE_FILE: &str = "prices.txt";
const MILLION: f64 = 1_000_000.0;
/// What writing a token into the prompt cache costs, as a multiple of a fresh input token:
/// Anthropic's prices for the five-minute and the one-hour cache.
const CACHE_WRITE_5M: f64 = 1.25;
const CACHE_WRITE_1H: f64 = 2.0;

/// What a million tokens cost, in USD.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input: f64,
    pub cached_input: f64,
    pub output: f64,
}

impl Price {
    /// The cost of `usage`; `input_tokens` counts the cached share and the tokens written to
    /// the cache too (see [`Usage`]). A cache write costs more than fresh input, and an hour's
    /// cache more than five minutes'.
    pub fn cost(&self, usage: &Usage) -> f64 {
        let cached = usage.cached_input_tokens.min(usage.input_tokens);
        let written = u64::from(usage.cache_written_tokens.unwrap_or(0)).min(usage.input_tokens - cached);
        let written_1h = u64::from(usage.cache_written_1h_tokens.unwrap_or(0)).min(written);
        let fresh = usage.input_tokens - cached - written;
        let written_cost = ((written - written_1h) as f64 * CACHE_WRITE_5M + written_1h as f64 * CACHE_WRITE_1H) * self.input;
        (fresh as f64 * self.input + written_cost + cached as f64 * self.cached_input + usage.output_tokens as f64 * self.output) / MILLION
    }

    /// What `tokens` of context cost to send again with no cache, over sending them cached.
    pub fn uncached_extra(&self, tokens: u64) -> f64 {
        tokens as f64 * (self.input - self.cached_input).max(0.0) / MILLION
    }
}

/// Prices by model id.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PriceTable(BTreeMap<String, Price>);

impl PriceTable {
    /// Read a price file; lines that do not parse are returned so the caller can say so.
    pub fn parse(text: &str) -> (Self, Vec<usize>) {
        let mut table = BTreeMap::new();
        let mut bad = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            let numbers: Option<Vec<f64>> = words.get(1..).and_then(|w| w.iter().map(|n| n.parse::<f64>().ok().filter(|v| *v >= 0.0)).collect());
            match (words.first(), numbers.as_deref()) {
                (Some(model), Some(&[input, cached_input, output])) if words.len() == 4 => {
                    table.insert((*model).to_string(), Price { input, cached_input, output });
                }
                _ => bad.push(i + 1),
            }
        }
        (Self(table), bad)
    }

    /// The file in the state folder that holds the user's own prices.
    pub fn file_path(state_dir: &Path) -> std::path::PathBuf {
        state_dir.join(PRICE_FILE)
    }

    pub fn price(&self, model: &str) -> Option<&Price> {
        self.0.get(model)
    }

    pub fn cost(&self, model: &str, usage: &Usage) -> Option<f64> {
        (usage.measurement == Measurement::Reported).then(|| self.price(model).map(|p| p.cost(usage))).flatten()
    }
}

/// What one model has used in this session.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spend {
    pub turns: u32,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    /// Dollars, over the turns that had a price.
    pub usd: f64,
    /// Turns with no price in the table, so `usd` leaves them out.
    pub unpriced_turns: u32,
    pub unreported_turns: u32,
}

/// What the session has used, by model.
#[derive(Debug, Clone, Default)]
pub struct Meter {
    by_model: BTreeMap<(ProviderId, String), Spend>,
    /// How each provider's CLI is funded; decides which rows are paid (see [`Meter::is_paid`]).
    fundings: Fundings,
}

impl Meter {
    /// Count paid use by the funding actually detected, not the catalog's label alone.
    pub fn set_fundings(&mut self, fundings: Fundings) {
        self.fundings = fundings;
    }

    pub fn fundings(&self) -> &Fundings {
        &self.fundings
    }

    /// Whether using the model costs money beyond the flat plan, or may: see [`Fundings::is_paid`].
    /// A custom endpoint or unknown billing counts as paid use, with no dollars invented.
    pub fn is_paid(&self, provider: ProviderId, model: &str) -> bool {
        self.fundings.is_paid(provider, model)
    }

    pub fn record(&mut self, provider: ProviderId, model: &str, usage: &Usage, prices: &PriceTable) {
        let s = self.by_model.entry((provider, model.to_string())).or_default();
        s.turns += 1;
        if usage.measurement == Measurement::Unavailable {
            s.unreported_turns += 1;
            return;
        }
        s.input_tokens += usage.input_tokens;
        s.cached_input_tokens += usage.cached_input_tokens;
        s.output_tokens += usage.output_tokens;
        match prices.cost(model, usage) {
            Some(c) => s.usd += c,
            None => s.unpriced_turns += 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.by_model.is_empty()
    }

    pub fn rows(&self) -> impl Iterator<Item = (ProviderId, &str, &Spend)> {
        self.by_model.iter().map(|((p, m), s)| (*p, m.as_str(), s))
    }

    /// Dollars and tokens used by paid models (per-token API or credits).
    pub fn paid(&self) -> (f64, u64) {
        self.rows().filter(|(p, m, _)| self.is_paid(*p, m)).fold((0.0, 0), |(usd, tok), (_, _, s)| (usd + s.usd, tok + s.input_tokens + s.output_tokens))
    }

    /// Turns of paid models that have no price, so their dollars are unknown.
    fn unpriced_paid_turns(&self) -> u32 {
        self.rows().filter(|(p, m, _)| self.is_paid(*p, m)).map(|(_, _, s)| s.unpriced_turns).sum()
    }

    fn unreported_paid_turns(&self) -> u32 {
        self.rows().filter(|(provider, model, _)| self.is_paid(*provider, model)).map(|(_, _, spend)| spend.unreported_turns).sum()
    }
}

/// `12400` as `12.4k`, `3200000` as `3.2m`.
pub fn short_count(n: u64) -> String {
    let trim = |v: f64, unit: &str| {
        let s = format!("{v:.1}");
        format!("{}{unit}", s.strip_suffix(".0").unwrap_or(&s))
    };
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => trim(n as f64 / 1_000.0, "k"),
        _ => trim(n as f64 / MILLION, "m"),
    }
}

/// Tokens and dollars by model, and what the paid ones add up to (`/cost`). Two short rows a
/// model, so the dollars are read on a narrow terminal too. Not for an empty meter.
pub fn meter_text(meter: &Meter) -> String {
    let mut out = String::new();
    for (provider, model, s) in meter.rows() {
        let unknown_billing = matches!(meter.fundings().get(provider), Some(Funding::Custom | Funding::Unknown));
        let cost = match (meter.is_paid(provider, model), s.unpriced_turns) {
            (false, _) => "plan".to_string(),
            (true, _) if unknown_billing => "billing unknown".to_string(),
            (true, _) if s.unreported_turns == s.turns => "cost unknown".to_string(),
            (true, 0) if s.unreported_turns == 0 => format!("${:.4}", s.usd),
            (true, 0) => format!("${:.4}+", s.usd),
            (true, n) if n + s.unreported_turns == s.turns => "no price set".to_string(),
            (true, _) => format!("${:.4}+ (some attempts unpriced)", s.usd),
        };
        let attempts = if s.turns == 1 { "1 attempt".to_string() } else { format!("{} attempts", s.turns) };
        let least = if s.unreported_turns > 0 { ">=" } else { "" };
        let tokens = if s.unreported_turns == s.turns {
            "tokens unknown".to_string()
        } else {
            let missing = if s.unreported_turns > 0 { format!("{} did not report · ", s.unreported_turns) } else { String::new() };
            format!("{missing}in {least}{} ({least}{} cached) · out {least}{}", short_count(s.input_tokens), short_count(s.cached_input_tokens), short_count(s.output_tokens))
        };
        let _ = writeln!(out, "  {:<9} {model}  {cost}", provider.as_str());
        let _ = writeln!(out, "  {:<9} {attempts} · {tokens}", "");
    }
    let (usd, tokens) = meter.paid();
    let (unpriced, unreported) = (meter.unpriced_paid_turns() > 0, meter.unreported_paid_turns() > 0);
    let _ = writeln!(out, "  Paid use so far: ${usd:.4}{}, {} tokens.", if unpriced || unreported { "+" } else { "" }, short_count(tokens));
    if unpriced {
        out.push_str("  Models with no price in prices.txt are not in the dollars.\n");
    }
    if unreported {
        out.push_str("  Paid totals are incomplete: some attempts did not report.\n");
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_catalog::domain::model_table as catalog;

    fn usage(input: u64, cached: u64, output: u64) -> Usage {
        Usage { input_tokens: input, cached_input_tokens: cached, output_tokens: output, context_tokens: None, ..Usage::default() }
    }

    fn prices() -> PriceTable {
        PriceTable::parse("deepseek-v4-pro 1.0 0.1 4.0\n# c\n").0
    }

    #[test]
    fn prices_parse_and_bad_lines_are_numbered() {
        let (t, bad) = PriceTable::parse("a 1 0.5 2\nb 1 2\nc x y z\n\nd -1 1 1\n");
        assert_eq!(bad, vec![2, 3, 5]);
        assert_eq!(t.price("a"), Some(&Price { input: 1.0, cached_input: 0.5, output: 2.0 }));
        assert!(t.price("b").is_none());
    }

    #[test]
    fn cost_splits_cached_from_fresh_input() {
        let p = Price { input: 1.0, cached_input: 0.1, output: 4.0 };
        let c = p.cost(&usage(1_000_000, 400_000, 100_000));
        assert!((c - 1.04).abs() < 1e-9, "{c}");
        assert!((p.uncached_extra(1_000_000) - 0.9).abs() < 1e-9);
        assert!(p.cost(&usage(10, 50, 0)) >= 0.0);
    }

    #[test]
    fn cache_writes_cost_more_than_fresh_input_and_an_hours_cache_most() {
        let p = Price { input: 1.0, cached_input: 0.1, output: 0.0 };
        let written = |five_min: u32, one_hour: u32| Usage { cache_written_tokens: Some(five_min + one_hour), cache_written_1h_tokens: Some(one_hour), ..usage(1_000_000, 0, 0) };
        assert!((p.cost(&written(0, 0)) - 1.0).abs() < 1e-9);
        assert!((p.cost(&written(400_000, 0)) - (0.6 + 0.5)).abs() < 1e-9, "five minutes: 1.25x");
        assert!((p.cost(&written(0, 400_000)) - (0.6 + 0.8)).abs() < 1e-9, "an hour: 2x");
        let odd = Usage { cache_written_tokens: Some(5), cache_written_1h_tokens: Some(9), ..usage(3, 0, 0) };
        assert!(p.cost(&odd).is_finite() && p.cost(&odd) >= 0.0, "counts larger than the input never underflow");
    }

    #[test]
    fn only_paid_models_count_as_paid_use() {
        let mut m = Meter::default();
        let t = prices();
        m.record(ProviderId::Claude, "claude-opus-5-5", &usage(5_000_000, 0, 1_000_000), &t);
        assert_eq!(m.paid(), (0.0, 0));
        m.record(ProviderId::DeepSeek, "deepseek-v4-pro", &usage(1_000_000, 0, 250_000), &t);
        let (usd, tokens) = m.paid();
        assert!((usd - 2.0).abs() < 1e-9);
        assert_eq!(tokens, 1_250_000);
        m.record(ProviderId::DeepSeek, "deepseek-flash", &usage(100, 0, 100), &t);
        assert_eq!(m.rows().find(|(_, id, _)| *id == "deepseek-flash").map(|(_, _, s)| s.unpriced_turns), Some(1));
        assert!(m.is_paid(ProviderId::Claude, "claude-fable-5-2"));
        assert!(m.is_paid(ProviderId::Claude, "not-a-model"));
    }

    #[test]
    fn unknown_paid_consumption_is_shown_as_unknown_not_as_free() {
        let prices = PriceTable::parse("deepseek-flash 1 0.1 2").0;
        let unknown = Usage { measurement: Measurement::Unavailable, ..Usage::default() };
        let mut meter = Meter::default();
        meter.record(ProviderId::DeepSeek, "deepseek-flash", &unknown, &prices);
        assert_eq!(meter.unreported_paid_turns(), 1);
        assert_eq!(prices.cost("deepseek-flash", &unknown), None);
        let text = meter_text(&meter);
        assert!(text.contains("deepseek-flash  cost unknown") && text.contains("1 attempt · tokens unknown") && text.contains("Paid totals are incomplete"), "{text}");
    }

    #[test]
    fn unknown_subscription_consumption_leaves_the_paid_totals_complete() {
        let mut meter = Meter::default();
        let unknown = Usage { measurement: Measurement::Unavailable, ..Usage::default() };
        meter.record(ProviderId::Claude, catalog::MODEL_MID, &unknown, &PriceTable::default());
        assert_eq!(meter.unreported_paid_turns(), 0);
        let text = meter_text(&meter);
        assert!(text.contains("1 attempt · tokens unknown") && !text.contains("Paid totals are incomplete"), "{text}");
    }

    #[test]
    fn a_reported_zero_remains_known_and_mixed_totals_are_marked_as_lower_bounds() {
        let prices = PriceTable::parse("deepseek-flash 1 0.1 2").0;
        let mut meter = Meter::default();
        meter.record(ProviderId::DeepSeek, "deepseek-flash", &Usage::default(), &prices);
        assert_eq!(meter.unreported_paid_turns(), 0);
        meter.record(ProviderId::DeepSeek, "deepseek-flash", &usage(20, 10, 5), &prices);
        meter.record(ProviderId::DeepSeek, "deepseek-flash", &Usage { measurement: Measurement::Unavailable, ..Usage::default() }, &prices);
        let text = meter_text(&meter);
        assert!(text.contains("  $0.0000+\n") && text.contains("3 attempts · 1 did not report · in >=20 (>=10 cached) · out >=5"), "{text}");
    }

    #[test]
    fn the_meter_screen() {
        let t = prices();
        let mut m = Meter::default();
        m.record(ProviderId::Claude, "claude-opus-5-5", &usage(12_400, 10_000, 800), &t);
        m.record(ProviderId::DeepSeek, "deepseek-v4-pro", &usage(1_000_000, 0, 0), &t);
        let s = meter_text(&m);
        let rows = [
            "  claude    claude-opus-5-5  plan",
            "            1 attempt · in 12.4k (10k cached) · out 800",
            "  deepseek  deepseek-v4-pro  $1.0000",
            "            1 attempt · in 1m (0 cached) · out 0",
            "  Paid use so far: $1.0000, 1m tokens.",
        ];
        assert_eq!(s.lines().collect::<Vec<_>>(), rows);
        m.record(ProviderId::DeepSeek, "deepseek-flash", &usage(1_000, 0, 0), &t);
        let s = meter_text(&m);
        assert!(s.contains("deepseek-flash  no price set\n"), "{s}");
        assert!(s.ends_with("  Paid use so far: $1.0000+, 1m tokens.\n  Models with no price in prices.txt are not in the dollars."), "{s}");
    }

    #[test]
    fn short_counts() {
        assert_eq!(short_count(999), "999");
        assert_eq!(short_count(12_400), "12.4k");
        assert_eq!(short_count(10_000), "10k");
        assert_eq!(short_count(3_200_000), "3.2m");
    }

    /// The reproduction from the inspection report: Codex configured with a custom model
    /// provider is not on the ChatGPT plan the catalog assumes.
    #[test]
    fn a_custom_codex_backend_counts_as_paid_and_shows_unknown_billing() {
        let mut meter = Meter::default();
        meter.set_fundings(Fundings::default().with(ProviderId::Codex, Funding::Custom));
        assert!(meter.is_paid(ProviderId::Codex, "gpt-6.1-terra"));
        assert!(!meter.is_paid(ProviderId::Claude, catalog::MODEL_MID), "other providers keep their plan");
        meter.record(ProviderId::Codex, "gpt-6.1-terra", &usage(1_000, 0, 500), &PriceTable::default());
        assert_eq!(meter.paid().1, 1_500);
        assert_eq!(meter.paid().0, 0.0, "no dollars are invented");
        let text = meter_text(&meter);
        assert!(text.contains("billing unknown"), "{text}");
    }

    #[test]
    fn a_native_login_behaves_as_before() {
        let mut meter = Meter::default();
        meter.set_fundings(Fundings::default().with(ProviderId::Codex, Funding::Login));
        meter.record(ProviderId::Codex, "gpt-6.1-terra", &usage(1_000, 0, 500), &PriceTable::default());
        assert_eq!(meter.paid(), (0.0, 0));
        assert!(meter_text(&meter).contains("plan"));
    }
}
