//! Which catalog ids each measured model stands for, and what it costs.
//!
//! Evaluators measure a model at its high, extra-high or max effort. The plain catalog id (the
//! provider's default effort) and its `-high` / `-xhigh` variants are credited with the model's
//! figures; `-low` and `-medium` variants, orchestrator modes and superseded models are not,
//! because nothing measured them, so they rank as unmeasured.

use super::source::Source;
use super::sources::*;

/// Dollars per million tokens.
#[derive(Debug, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub source: &'static Source,
}

impl Price {
    /// One number to compare prices by: three input tokens to one output token, the blend
    /// Artificial Analysis uses.
    pub fn blended(&self) -> f64 {
        (3.0 * self.input + self.output) / 4.0
    }
}

/// Dollars a model spent per task of a measured suite.
#[derive(Debug, PartialEq)]
pub struct CostPerTask {
    pub usd: f64,
    pub source: &'static Source,
}

/// One measured model and the catalog ids that run it, best-credited first.
#[derive(Debug, PartialEq)]
pub struct Family {
    pub name: &'static str,
    pub ids: &'static [&'static str],
    /// Cost per Artificial Analysis Intelligence Index task: the one cost measured the same way
    /// for most models.
    pub cost_per_task: Option<CostPerTask>,
    pub price: Option<Price>,
}

pub const FABLE_5_2: &str = "Claude Fable 5.2";
pub const OPUS_5_6: &str = "Claude Opus 5.6";
pub const SONNET_5_6: &str = "Claude Sonnet 5.6";
pub const OPUS_5_5: &str = "Claude Opus 5.5";
pub const SONNET_5_5: &str = "Claude Sonnet 5.5";
pub const HAIKU_5_5: &str = "Claude Haiku 5.5";
pub const GPT_6_3_ASTRA: &str = "GPT-6.3 Astra";
pub const GPT_6_2_ASTRA: &str = "GPT-6.2 Astra";
pub const GPT_6_2_SOL: &str = "GPT-6.2 Sol";
pub const GPT_6_1_SOL: &str = "GPT-6.1 Sol";
pub const GPT_6_1_TERRA: &str = "GPT-6.1 Terra";
pub const GPT_6_ASTRA: &str = "GPT-6 Astra";
pub const GPT_6_LUNA: &str = "GPT-6 Luna";
pub const CARBON: &str = "Gemini 4 Carbon";
pub const NEON: &str = "Gemini 4 Neon";
pub const ARGON: &str = "Gemini 4 Argon";
pub const HYDROGEN: &str = "Gemini 4 Hydrogen";
pub const HELIUM: &str = "Gemini Helium";
pub const FLASH_3_8: &str = "Gemini 3.8 Flash";
pub const GROK_4_7: &str = "Grok 4.7";
pub const GROK_4_6: &str = "Grok 4.6";
pub const GROK_4_5: &str = "Grok 4.5";
pub const DEEPSEEK_PRO: &str = "DeepSeek V4 Pro 0813";
pub const DEEPSEEK_FLASH: &str = "DeepSeek V4.1 Flash 1017";

const fn cost(usd: f64, source: &'static Source) -> Option<CostPerTask> {
    Some(CostPerTask { usd, source })
}

const fn price(input: f64, output: f64, source: &'static Source) -> Option<Price> {
    Some(Price { input, output, source })
}

const fn family(name: &'static str, ids: &'static [&'static str], cost_per_task: Option<CostPerTask>, price: Option<Price>) -> Family {
    Family { name, ids, cost_per_task, price }
}

pub static FAMILIES: &[Family] = &[
    family(FABLE_5_2, &["claude-fable-5-2"], cost(26.54, &AA_LEADERBOARD), price(8.0, 40.0, &ANTHROPIC_OPUS_DOCS)),
    family(OPUS_5_6, &["claude-opus-5-6"], None, price(4.0, 20.0, &ANTHROPIC_CLAUDE_5_6)),
    family(SONNET_5_6, &["claude-sonnet-5-6"], None, price(2.0, 10.0, &ANTHROPIC_CLAUDE_5_6)),
    family(OPUS_5_5, &["claude-opus-5-5", "claude-opus-5-5-high"], cost(10.04, &AA_LEADERBOARD), price(4.0, 20.0, &ANTHROPIC_OPUS_DOCS)),
    family(SONNET_5_5, &["claude-sonnet-5-5", "claude-sonnet-5-5-high"], cost(10.02, &AA_LEADERBOARD), price(2.0, 10.0, &ANTHROPIC_OPUS_DOCS)),
    family(HAIKU_5_5, &["claude-haiku-5-5"], cost(0.41, &AA_LEADERBOARD), None),
    family(GPT_6_3_ASTRA, &["gpt-6.3-astra"], cost(6.13, &AA_GPT_6_3), price(8.0, 40.0, &AA_GPT_6_3)),
    family(GPT_6_2_ASTRA, &["gpt-6.2-astra"], cost(4.00, &AA_LEADERBOARD), price(8.0, 40.0, &OPENAI_PRICING)),
    family(GPT_6_2_SOL, &["gpt-6.2-sol"], cost(1.01, &AA_LEADERBOARD), price(2.0, 10.0, &OPENAI_PRICING)),
    family(GPT_6_1_SOL, &["gpt-6.1-sol"], cost(1.27, &AA_INDEX_V5), price(2.0, 10.0, &OPENAI_PRICING)),
    family(GPT_6_1_TERRA, &["gpt-6.1-terra"], cost(0.96, &AA_LEADERBOARD), price(1.0, 5.0, &DATASTUDIOS_PRICES)),
    family(GPT_6_ASTRA, &["gpt-6-astra"], cost(6.24, &AA_INDEX_V5), price(10.0, 50.0, &OPENAI_PRICING)),
    family(GPT_6_LUNA, &["gpt-6-luna"], cost(0.15, &AA_LEADERBOARD), None),
    family(CARBON, &["gemini-4-carbon", "gemini-4-carbon-high"], cost(7.76, &AA_LEADERBOARD), price(4.0, 20.0, &AA_CARBON)),
    family(
        NEON,
        &["gemini-4-neon", "gemini-4-neon-high", "gemini-4-neon-xhigh"],
        cost(6.44, &AA_LEADERBOARD),
        price(3.0, 15.0, &AA_NEON),
    ),
    family(ARGON, &["gemini-4-argon"], cost(7.06, &AA_LEADERBOARD), price(4.0, 20.0, &AA_ARGON)),
    family(
        HYDROGEN,
        &["gemini-4-hydrogen", "gemini-4-hydrogen-high", "gemini-4-hydrogen-xhigh"],
        cost(3.16, &AA_LEADERBOARD),
        price(1.5, 7.5, &DATASTUDIOS_PRICES),
    ),
    family(HELIUM, &["gemini-helium"], cost(3.80, &AA_HELIUM_MODEL), price(1.5, 7.5, &AA_HELIUM_MODEL)),
    family(FLASH_3_8, &["gemini-3.8-flash"], None, price(0.75, 3.75, &GOOGLE_FLASH_POST)),
    family(GROK_4_7, &["grok-4.7"], cost(7.77, &AA_LEADERBOARD), price(2.0, 6.0, &AA_GROK_4_7)),
    family(GROK_4_6, &["grok-4.6"], None, price(2.0, 6.0, &AA_GROK_4_7)),
    family(GROK_4_5, &["grok-4.5"], None, None),
    family(DEEPSEEK_PRO, &["deepseek-v4-pro"], cost(1.77, &AA_LEADERBOARD), price(1.32, 3.96, &DEEPSEEK_PRICING)),
    family(DEEPSEEK_FLASH, &["deepseek-flash"], cost(0.60, &AA_LEADERBOARD), price(0.30, 1.20, &DEEPSEEK_PRICING)),
];

/// The measured model a catalog id runs, and its place among that model's ids.
pub fn family_of(id: &str) -> Option<(&'static Family, usize)> {
    FAMILIES.iter().find_map(|f| f.ids.iter().position(|i| *i == id).map(|at| (f, at)))
}
