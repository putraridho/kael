//! Every source the evidence table cites. A figure, price or cost names one of these, so the
//! route line can say who measured it and when.

use super::source::Origin::{Independent, Vendor};
use super::source::{Day, Source};

const fn source(evaluator: &'static str, url: &'static str, date: Day, origin: super::source::Origin) -> Source {
    Source { evaluator, url, date, origin, edition: None }
}

/// The Intelligence Index v5 leaderboard with cost per index task (read 2026-12-07; the page
/// carries no date of its own).
pub static AA_LEADERBOARD: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/leaderboards/models", Day::new(2026, 12, 7), Independent);
/// The Coding Agent Index v1.1, each model in its own harness, as captured on 2026-12-06 by the
/// BenchLM mirror (https://benchlm.ai/benchmarks/aacodingagents).
pub static AA_CODING_AGENTS: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/agents/coding-agents", Day::new(2026, 12, 6), Independent);
/// The Intelligence Index v5 launch, with GPT-6 Astra and GPT-6.1 Sol scores and costs.
pub static AA_INDEX_V5: Source = source(
    "Artificial Analysis",
    "https://artificialanalysis.ai/articles/artificial-analysis-intelligence-index-v5",
    Day::new(2026, 10, 27),
    Independent,
);
/// Gemini 4 Carbon's write-up: Opus 5.5's hallucination rate, both models' prices.
pub static AA_CARBON: Source = source(
    "Artificial Analysis",
    "https://artificialanalysis.ai/articles/gemini-4-carbon-new-number-1",
    Day::new(2026, 10, 28),
    Independent,
);
/// The AA-Omniscience page (read 2026-12-07): the lowest hallucination rates.
pub static AA_OMNISCIENCE: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/evaluations/omniscience", Day::new(2026, 12, 7), Independent);
/// GPT-6.2 Astra and Sol: hallucination rates and prices.
pub static AA_GPT_6_2: Source = source(
    "Artificial Analysis",
    "https://artificialanalysis.ai/articles/openai-has-the-2-model-in-the-intelligence-index-with-the-release-of-gpt-6-2-astra-and-gpt-6-2-sol",
    Day::new(2026, 11, 17),
    Independent,
);
/// GPT-6.3 Astra's write-up (Dec 11, 2026): Intelligence Index 64 at max, $6.13 per index task,
/// Codex at 55 on the Coding Agent Index, a 64% hallucination rate, and $8/$40 below 272K input
/// tokens ($16/$60 for the whole request above it).
pub static AA_GPT_6_3: Source = source(
    "Artificial Analysis",
    "https://artificialanalysis.ai/articles/gpt-6-3-astra-new-number-two-intelligence",
    Day::new(2026, 12, 11),
    Independent,
);
/// GPT-6.3 Astra's model page (read 2026-12-12): text, image, video and speech in.
pub static AA_GPT_6_3_MODEL: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/models/gpt-6-3-astra", Day::new(2026, 12, 12), Independent);
/// Gemini Helium's model page (read 2026-12-19): Intelligence Index 55 at extra-high effort,
/// $3.80 per Index task, $1.50 and $7.50 per million tokens in and out.
pub static AA_HELIUM_MODEL: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/models/gemini-helium", Day::new(2026, 12, 19), Independent);
/// Gemini Helium's Terminal-Bench 4.1 run on Vals AI (xhigh effort, read 2026-12-22).
pub static VALS_HELIUM: Source =
    source("Vals AI", "https://www.vals.ai/benchmarks/terminal-bench-4-1", Day::new(2026, 12, 22), Independent).of_edition("4.1");
/// LMArena's Code/WebDev board for Gemini Helium (xhigh effort, read 2026-12-22).
pub static ARENA_WEBDEV_HELIUM: Source =
    source("LMArena", "https://arena.ai/leaderboard/code/webdev", Day::new(2026, 12, 22), Independent);
/// Claude Opus 5.6 and Sonnet 5.6 on Artificial Analysis (read 2026-12-22): Intelligence Index
/// 65 and 59 at max effort. No Coding Agent Index or cost per task yet.
pub static AA_CLAUDE_5_6: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/leaderboards/models", Day::new(2026, 12, 22), Independent);
/// Claude Opus 5.6's Terminal-Bench 4.1 run (max effort, read 2026-12-22).
pub static VALS_OPUS_5_6: Source =
    source("Vals AI", "https://www.vals.ai/benchmarks/terminal-bench-4-1", Day::new(2026, 12, 22), Independent).of_edition("4.1");
/// Gemini 4 Argon's write-up: hallucination rates of Argon, GPT-6 Astra and GPT-6.1 Sol, Argon's price.
pub static AA_ARGON: Source = source(
    "Artificial Analysis",
    "https://artificialanalysis.ai/articles/gemini-4-argon-google-top-three-labs",
    Day::new(2026, 9, 30),
    Independent,
);
/// Grok 4.7's write-up: hallucination rate and price (the same as Grok 4.6's).
pub static AA_GROK_4_7: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/articles/benchmarking-grok-4-7", Day::new(2026, 9, 21), Independent);
/// Gemini 4 Neon's write-up: price, and its video input.
pub static AA_NEON: Source = source(
    "Artificial Analysis",
    "https://artificialanalysis.ai/articles/gemini-4-neon-intelligence-gain",
    Day::new(2026, 11, 18),
    Independent,
);
/// Terminal-Bench 4.1 as Vals AI runs it (updated 2026-12-10). 4.1 keeps 4.0's 66 tasks and
/// regrades the runs with updated verifiers; Vals runs new models on 4.1 only.
pub static VALS_TERMINAL_BENCH: Source =
    source("Vals AI", "https://www.vals.ai/benchmarks/terminal-bench-4-1", Day::new(2026, 12, 10), Independent).of_edition("4.1");
/// GPT-6.3 Astra's Vals AI page (Dec 11, 2026, max effort): its Terminal-Bench 4.1 run, which
/// came after the leaderboard read above.
pub static VALS_GPT_6_3_ASTRA: Source =
    source("Vals AI", "https://www.vals.ai/models/openai_gpt-6.3-astra", Day::new(2026, 12, 11), Independent).of_edition("4.1");
/// Terminal-Bench 4.0 as Vals AI ran it (updated 2026-12-02): kept for the models Vals has not
/// regraded on 4.1. Across the 11 models on both boards (DeepSeek Flash aside, +10.6) 4.1
/// moves a score by -3.0 to +2.5 points, +0.2 on average, so a 4.0 figure stands in without a
/// discount.
pub static VALS_TERMINAL_BENCH_4_0: Source =
    source("Vals AI", "https://vals.ai/benchmarks/terminal-bench-4", Day::new(2026, 12, 2), Independent).of_edition("4.0");
/// Vals AI's CyberBench (updated 2026-11-19). Refusals count as failures, so models with strict
/// safeguards score low: Claude Opus 5.5 scores 55.36% here and 74.58% under Anthropic's Cyber
/// Verification Program; the table keeps the standard figure.
pub static VALS_CYBER: Source = source("Vals AI", "https://vals.ai/benchmarks/cyber", Day::new(2026, 11, 19), Independent);
/// LMArena's WebDev board (Nov 22, 2026).
pub static ARENA_WEBDEV: Source = source("LMArena", "https://arena.ai/leaderboard/code/webdev", Day::new(2026, 11, 22), Independent);
/// LMArena's Text board (Nov 22, 2026).
pub static ARENA_TEXT: Source = source("LMArena", "https://arena.ai/leaderboard/text", Day::new(2026, 11, 22), Independent);
/// Google's Gemini 4 Argon model card, with rival columns.
pub static GOOGLE_ARGON_CARD: Source = source(
    "Google DeepMind",
    "https://deepmind.google/models/model-cards/gemini-4-argon/",
    Day::new(2026, 10, 13),
    Vendor,
);
/// Google's Gemini 4 Carbon model card, with rival columns.
pub static GOOGLE_CARBON_CARD: Source = source(
    "Google DeepMind",
    "https://deepmind.google/models/model-cards/gemini-4-carbon/",
    Day::new(2026, 11, 10),
    Vendor,
);
/// Google's Gemini 4 Neon model card, with rival columns.
pub static GOOGLE_NEON_CARD: Source =
    source("Google DeepMind", "https://deepmind.google/models/model-cards/gemini-4-neon/", Day::new(2026, 11, 18), Vendor);
/// "All Gemini models can process video data" (Gemini API docs, last updated 2026-10-13).
/// Hydrogen, Carbon and Neon came out after this date; the page's claim covers all models.
pub static GOOGLE_VIDEO_DOCS: Source =
    source("Google", "https://ai.google.dev/gemini-api/docs/video-understanding", Day::new(2026, 10, 13), Vendor);
/// Gemini 3.8 Flash's launch post: its introductory price, until Dec 31, 2026.
pub static GOOGLE_FLASH_POST: Source = source(
    "Google",
    "https://blog.google/innovation-and-ai/models-and-research/gemini-models/3-8-flash-and-3-8-flash-cyber/",
    Day::new(2026, 9, 2),
    Vendor,
);
/// Anthropic's Claude Fable page, with a Gemini 4 Carbon column.
pub static ANTHROPIC_FABLE: Source = source("Anthropic", "https://anthropic.com/claude/fable", Day::new(2026, 11, 9), Vendor);
/// Claude Opus 5.5's launch post: Anthropic's own Terminal-Bench 4.0 run (xhigh effort).
pub static ANTHROPIC_OPUS_NEWS: Source =
    source("Anthropic", "https://anthropic.com/news/claude-opus-5-5", Day::new(2026, 9, 22), Vendor).of_edition("4.0");
/// Claude Opus 5.5's model page: text and images in, no video; Fable 5.2, Opus 5.5 and Sonnet
/// 5.5 prices.
pub static ANTHROPIC_OPUS_DOCS: Source = source(
    "Anthropic",
    "https://platform.claude.com/docs/en/models/opus-5-5/overview.md",
    Day::new(2026, 9, 22),
    Vendor,
);
/// Anthropic's Claude Opus 5.6 and Sonnet 5.6 launch: prices unchanged from 5.5, thinking
/// always on.
pub static ANTHROPIC_CLAUDE_5_6: Source =
    source("Anthropic", "https://www.anthropic.com/claude-opus-5-6-and-sonnet-5-6", Day::new(2026, 12, 21), Vendor);
/// OpenAI's API price list (read 2026-12-07).
pub static OPENAI_PRICING: Source = source("OpenAI", "https://developers.openai.com/api/docs/pricing", Day::new(2026, 12, 7), Vendor);
/// DeepSeek's price list (read 2026-12-07): `deepseek-flash` is DeepSeek-V4.1-Flash-1017 and
/// `deepseek-v4-pro` is DeepSeek-V4-Pro-0813; the peak-hour prices are recorded.
pub static DEEPSEEK_PRICING: Source =
    source("DeepSeek", "https://api-docs.deepseek.com/quick_start/pricing", Day::new(2026, 12, 7), Vendor);
/// A price comparison quoting Google's Hydrogen launch post and OpenAI's price list for Terra.
pub static DATASTUDIOS_PRICES: Source = source(
    "DataStudios",
    "https://www.datastudios.org/post/gemini-4-hydrogen-vs-gpt-6-1-terra-claude-sonnet-5-5-api-prices-task-costs",
    Day::new(2026, 11, 12),
    Independent,
);

/// MiniMax M4's launch as The Decoder reports it from Artificial Analysis (Dec 5, 2026): it and
/// Kimi K3.1 Pro at 47 on the Intelligence Index, $1.74 and $3.68 per Index task.
pub static AA_MINIMAX_M4: Source = source(
    "Artificial Analysis",
    "https://the-decoder.com/minimax-m4-ties-kimi-k3-1-pro-as-the-top-open-chinese-ai-model-while-cutting-task-costs-by-more-than-half/",
    Day::new(2026, 12, 5),
    Independent,
);
/// GLM-5.4 on the Intelligence Index v5.0.2 (Dec 18, 2026), as a comparison on DEV quotes it.
pub static AA_GLM_5_4: Source = source(
    "Artificial Analysis",
    "https://dev.to/buluo/minimax-m4-kimi-k31-pro-glm-54-and-deepseek-v41-flash-december-2026-llm-benchmarks-and-api-2563",
    Day::new(2026, 12, 18),
    Independent,
);
/// The Intelligence Index for open models that only the page of 2026-12-25 has. The index moved
/// on since [`AA_LEADERBOARD`] was read: models on both read 0 to 4 points lower here and cost
/// more per task, so the models that have only this figure are held back a little, never put ahead.
pub static AA_OPEN_MODELS: Source =
    source("Artificial Analysis", "https://artificialanalysis.ai/leaderboards/models", Day::new(2026, 12, 25), Independent);
/// The Coding Agent Index as the BenchLM mirror captured it on 2026-12-24. Its DeepSeek Flash
/// 1017 row reads the same 36.8 as [`AA_CODING_AGENTS`].
pub static AA_CODING_AGENTS_OPEN: Source =
    source("Artificial Analysis", "https://benchlm.ai/benchmarks/aacodingagents", Day::new(2026, 12, 24), Independent);
/// Terminal-Bench 4.1 on Vals AI, the open models' rows (updated 2026-12-22).
pub static VALS_OPEN_MODELS: Source =
    source("Vals AI", "https://www.vals.ai/benchmarks/terminal-bench-4-1", Day::new(2026, 12, 22), Independent).of_edition("4.1");
/// LMArena's WebDev board of Dec 15, 2026: MiniMax M4 and Qwen4 Max.
pub static ARENA_WEBDEV_OPEN: Source =
    source("LMArena", "https://arena.ai/leaderboard/code/webdev", Day::new(2026, 12, 15), Independent);
/// The price list of OpenCode's Go plan (read 2026-12-25). The plan is paid by the month; these
/// prices say how fast a model uses up its allowance.
pub static OPENCODE_GO_LIST: Source =
    source("OpenCode", "https://opencode.ai/inference/go/v1/models", Day::new(2026, 12, 25), Vendor);

/// Every source above, so tests can check each one is used and well formed.
#[cfg(test)]
pub static ALL: [&Source; 41] = [
    &AA_LEADERBOARD,
    &AA_CODING_AGENTS,
    &AA_INDEX_V5,
    &AA_CARBON,
    &AA_OMNISCIENCE,
    &AA_GPT_6_2,
    &AA_GPT_6_3,
    &AA_GPT_6_3_MODEL,
    &AA_HELIUM_MODEL,
    &VALS_HELIUM,
    &ARENA_WEBDEV_HELIUM,
    &AA_CLAUDE_5_6,
    &VALS_OPUS_5_6,
    &ANTHROPIC_CLAUDE_5_6,
    &AA_ARGON,
    &AA_GROK_4_7,
    &AA_NEON,
    &VALS_TERMINAL_BENCH,
    &VALS_GPT_6_3_ASTRA,
    &VALS_TERMINAL_BENCH_4_0,
    &VALS_CYBER,
    &ARENA_WEBDEV,
    &ARENA_TEXT,
    &GOOGLE_ARGON_CARD,
    &GOOGLE_CARBON_CARD,
    &GOOGLE_NEON_CARD,
    &GOOGLE_VIDEO_DOCS,
    &GOOGLE_FLASH_POST,
    &ANTHROPIC_FABLE,
    &ANTHROPIC_OPUS_NEWS,
    &ANTHROPIC_OPUS_DOCS,
    &OPENAI_PRICING,
    &DEEPSEEK_PRICING,
    &DATASTUDIOS_PRICES,
    &AA_MINIMAX_M4,
    &AA_GLM_5_4,
    &AA_OPEN_MODELS,
    &AA_CODING_AGENTS_OPEN,
    &VALS_OPEN_MODELS,
    &ARENA_WEBDEV_OPEN,
    &OPENCODE_GO_LIST,
];
