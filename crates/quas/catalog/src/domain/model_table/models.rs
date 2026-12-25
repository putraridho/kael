use super::{Billing, ModelSpec, TaskType, Tier};
use kael_shared::ProviderId;

/// Cheap model for confidently-simple turns.
pub const MODEL_CHEAP: &str = "claude-haiku-5-5";
/// Mid model for everyday coding, and for anything simple-but-uncertain or unclear.
pub const MODEL_MID: &str = "claude-sonnet-5-6";
/// Strong model for planning, tradeoffs, hard debugging, and security-sensitive work.
pub const MODEL_STRONG: &str = "claude-opus-5-6";
/// Top model for the hardest turns, used by the gateway only (`Router::with_top_threshold`).
pub const MODEL_TOP: &str = "claude-fable-5-2";

const K: u64 = 1_000;
const M: u64 = 1_000_000;
/// Gemini 4 Neon's window in Antigravity, which Kael runs it through: "up to 512K context"
/// in Antigravity's model docs (https://antigravity.google/docs/models, read Dec 2026) and in
/// Google's launch post of Nov 18, 2026. The Neon model card's 1M is the API's limit, not
/// Antigravity's.
const NEON_IN_ANTIGRAVITY: u64 = 512 * K;

const fn spec(
    provider: ProviderId,
    id: &'static str,
    tier: Tier,
    billing: Billing,
    context_tokens: u64,
    very_hard_only: bool,
) -> ModelSpec {
    ModelSpec { provider, id, tier, billing, context_tokens, very_hard_only, routed: true, only_when_listed: false }
}

/// A model a newer one of its line replaces (see [`ModelSpec::routed`]).
const fn superseded(spec: ModelSpec) -> ModelSpec {
    ModelSpec { routed: false, ..spec }
}

/// A model that only exists when the provider's own model list advertises it.
const fn listed_only(spec: ModelSpec) -> ModelSpec {
    ModelSpec { only_when_listed: true, ..spec }
}

use Billing::{Credits, PerToken, Subscription};
use ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok, NanoGpt, Oathbreaker, OpenCodeGo};
use Tier::{Everyday, Light, Top};

/// Facts verified against the provider CLIs, caches and API endpoints on 2026-12-01; GPT-6.3
/// Astra (launched 2026-12-11, `codex --model gpt-6.3-astra`) keeps GPT-6.2 Astra's 272K, the
/// input size past which OpenAI bills a whole request at the higher rate.
/// Ids are unique across providers. The older Claude models (Fable 5.1 down to Haiku 4.5, from
/// Anthropic's model list on 2026-12-04), GPT-6 Sol and GPT-5.6 Luna are superseded: they
/// come after the current ones, can be picked with `/model` and are a last fallback, never the
/// router's choice. GPT-5.6 Sol and Terra are gone: OpenAI retires them from Codex on
/// 2026-12-23 (Beinsure, https://beinsure.com/news/openai-updates-codex-with-gpt-6-3-astra/),
/// so a turn pinned to one would fail. Gemini Helium (`gemini-helium`, generally available
/// 2026-12-18) replaces Gemini 4 Hydrogen at the same price; Antigravity still lists Hydrogen,
/// so both stay, and Antigravity's own model list decides which a login can use. Antigravity
/// takes Helium's effort as a session option, not an id suffix. Helium has Intelligence
/// Index, Terminal-Bench 4.1, and WebDev Arena figures, but no Coding Agent Index yet, so
/// Hydrogen still ranks ahead of it for tasks weighted toward Coding Agent Index. Mythos is
/// left out because only verified organizations can use it.
/// Claude Opus 5.6 and Sonnet 5.6 (Anthropic, 2026-12-21) keep 5.5's prices ($4/$20 and
/// $2/$10 per million tokens) and always think: a request that turns thinking off is refused.
/// 5.6 is listed before 5.5 so automatic picks that take the first model of a tier (moving up
/// after a failed check, a worker's stand-in) and cost-and-score ties prefer the newer line.
/// A bare "opus" or "sonnet" names [`MODEL_STRONG`] or [`MODEL_MID`], the models `kael-claude`
/// switches between.
/// Gemini 4 Argon and Gemini 3.8 Flash left Antigravity's consumer plans around 2026-11-30 and
/// remain on Enterprise (Antigravity's model docs; FourWeekMBA,
/// https://fourweekmba.com/ai-google-antigravitys-free-tier-drops-from-5-models-to-1/): they
/// stay listed, and a login whose model list lacks them simply cannot use them. DeepSeek Flash
/// is an everyday model that light work may also use (see `evidence::tiers`).
static MODELS: &[ModelSpec] = &[
    spec(Claude, "claude-opus-5-6", Top, Subscription, M, false),
    spec(Claude, "claude-sonnet-5-6", Everyday, Subscription, M, false),
    spec(Claude, "claude-opus-5-5", Top, Subscription, M, false),
    spec(Claude, "claude-sonnet-5-5", Everyday, Subscription, M, false),
    spec(Claude, "claude-haiku-5-5", Light, Subscription, M, false),
    spec(Claude, "claude-fable-5-2", Top, Credits, M, true),
    superseded(spec(Claude, "claude-fable-5-1", Top, Credits, M, true)),
    superseded(spec(Claude, "claude-fable-5", Top, Credits, M, true)),
    superseded(spec(Claude, "claude-opus-5", Top, Subscription, M, false)),
    superseded(spec(Claude, "claude-opus-4-8", Top, Subscription, M, false)),
    superseded(spec(Claude, "claude-opus-4-7", Top, Subscription, M, false)),
    superseded(spec(Claude, "claude-opus-4-6", Top, Subscription, M, false)),
    superseded(spec(Claude, "claude-sonnet-5", Everyday, Subscription, M, false)),
    superseded(spec(Claude, "claude-sonnet-4-6", Everyday, Subscription, M, false)),
    superseded(spec(Claude, "claude-haiku-4-5", Light, Subscription, 200 * K, false)),
    spec(Codex, "gpt-6.3-astra", Top, Subscription, 272 * K, true),
    spec(Codex, "gpt-6.2-astra", Top, Subscription, 272 * K, true),
    spec(Codex, "gpt-6.2-sol", Top, Subscription, 500 * K, false),
    spec(Codex, "gpt-6.1-sol", Top, Subscription, 500 * K, false),
    spec(Codex, "gpt-6.1-terra", Everyday, Subscription, 500 * K, false),
    spec(Codex, "gpt-6-astra", Top, Subscription, 272 * K, true),
    superseded(spec(Codex, "gpt-6-sol", Top, Subscription, 272 * K, false)),
    spec(Codex, "gpt-6-luna", Light, Subscription, 272 * K, false),
    superseded(spec(Codex, "gpt-5.6-luna", Light, Subscription, 272 * K, false)),
    listed_only(spec(Codex, "jitera", Everyday, Subscription, M, false)),
    listed_only(spec(Codex, "jitera-small", Light, Subscription, M, false)),
    listed_only(spec(Codex, "claude-opus-5-5", Top, Subscription, M, false)),
    listed_only(spec(Codex, "claude-sonnet-5-5", Everyday, Subscription, M, false)),
    listed_only(spec(Codex, "claude-haiku-5-5", Light, Subscription, M, false)),
    superseded(listed_only(spec(Codex, "claude-opus-5", Top, Subscription, M, false))),
    superseded(listed_only(spec(Codex, "claude-sonnet-5", Everyday, Subscription, M, false))),
    superseded(listed_only(spec(Codex, "claude-haiku-4-5", Light, Subscription, 200 * K, false))),
    listed_only(spec(Codex, "GLM-5.3-Flash-UNCENSORED-FP8", Light, Subscription, 272 * K, false)),
    spec(Gemini, "gemini-4-carbon-high", Top, Subscription, M, true),
    spec(Gemini, "gemini-4-carbon-medium", Top, Subscription, M, true),
    spec(Gemini, "gemini-4-carbon-low", Top, Subscription, M, true),
    spec(Gemini, "gemini-4-neon-high", Top, Subscription, NEON_IN_ANTIGRAVITY, false),
    spec(Gemini, "gemini-4-neon-xhigh", Top, Subscription, NEON_IN_ANTIGRAVITY, false),
    spec(Gemini, "gemini-4-neon-medium", Top, Subscription, NEON_IN_ANTIGRAVITY, false),
    spec(Gemini, "gemini-4-neon-low", Top, Subscription, NEON_IN_ANTIGRAVITY, false),
    spec(Gemini, "gemini-helium", Everyday, Subscription, M, false),
    spec(Gemini, "gemini-4-hydrogen-high", Everyday, Subscription, M, false),
    spec(Gemini, "gemini-4-hydrogen-xhigh", Everyday, Subscription, M, false),
    spec(Gemini, "gemini-4-hydrogen-medium", Everyday, Subscription, M, false),
    spec(Gemini, "gemini-4-hydrogen-low", Everyday, Subscription, M, false),
    spec(Gemini, "gemini-pro-orchestrator", Top, Subscription, M, false),
    spec(Gemini, "gemini-pro-orchestrator-neon", Top, Subscription, NEON_IN_ANTIGRAVITY, false),
    spec(Gemini, "gemini-pro-orchestrator-argon", Top, Subscription, M, false),
    spec(Gemini, "claude-opus-5-5-high", Top, Subscription, M, false),
    spec(Gemini, "claude-opus-5-5-medium", Top, Subscription, M, false),
    spec(Gemini, "claude-opus-5-5-low", Top, Subscription, M, false),
    spec(Gemini, "claude-sonnet-5-5-high", Everyday, Subscription, M, false),
    spec(Gemini, "claude-sonnet-5-5-medium", Everyday, Subscription, M, false),
    spec(Gemini, "claude-sonnet-5-5-low", Everyday, Subscription, M, false),
    spec(Gemini, "gemini-4-carbon", Top, Subscription, M, true),
    spec(Gemini, "gemini-4-neon", Top, Subscription, NEON_IN_ANTIGRAVITY, false),
    listed_only(spec(Gemini, "gemini-4-argon", Top, Subscription, M, false)),
    spec(Gemini, "gemini-4-hydrogen", Everyday, Subscription, M, false),
    listed_only(spec(Gemini, "gemini-3.8-flash", Light, Subscription, M, false)),
    spec(DeepSeek, "deepseek-v4-pro", Top, PerToken, M, false),
    spec(DeepSeek, "deepseek-flash", Everyday, PerToken, M, false),
    spec(Grok, "grok-4.7", Top, Subscription, 500 * K, false),
    spec(Grok, "grok-4.6", Top, Subscription, 500 * K, false),
    spec(Grok, "grok-4.5", Everyday, Subscription, 500 * K, false),
];

/// Every known model: the providers' own, OpenCode Go's ([`crate::domain::opencode_go::MODELS`]),
/// then the uncensored models typed into the built-in hosts' files
/// ([`crate::domain::uncensored::routed_models`]), which route like any other.
pub fn models() -> &'static [ModelSpec] {
    static ALL: std::sync::LazyLock<Vec<ModelSpec>> =
        std::sync::LazyLock::new(|| MODELS.iter().chain(crate::domain::opencode_go::MODELS).cloned().chain(crate::domain::uncensored::routed_models()).collect());
    &ALL
}

/// Every known model of `provider` as `(provider, id)` pairs, the shape of a turn's set of
/// skipped models: extending that set with this skips the provider.
pub fn every_model_of(provider: ProviderId) -> impl Iterator<Item = (ProviderId, String)> {
    models().iter().filter(move |m| m.provider == provider).map(|m| (m.provider, m.id.to_string()))
}

/// Look a model up by its provider and id.
pub fn find(provider: ProviderId, id: &str) -> Option<&'static ModelSpec> {
    models().iter().find(|m| m.provider == provider && m.id == id)
}

/// Look a model up by id alone (ids are unique across providers). Only for ids written in
/// code, so an unknown id is a programming error caught by tests.
#[cfg(test)]
pub(super) fn by_id(id: &str) -> &'static ModelSpec {
    models().iter().find(|m| m.id == id).unwrap_or_else(|| panic!("unknown model `{id}`"))
}

/// Models whose provider drops attached images before the model sees them: DeepSeek V4 Pro
/// replaces every image with the text `[Unsupported Image]` (DeepSeek's Anthropic API guide,
/// read 2026-12-12), while DeepSeek Flash takes images. GLM-5.3 takes text only (OpenCode Go's
/// model list, read 2026-12-25). Every other model here reads images.
const BLIND_TO_IMAGES: &[&str] = &["deepseek-v4-pro", "glm-5.3"];

/// Whether this model sees the images attached to a turn.
pub fn sees_images(spec: &ModelSpec) -> bool {
    !BLIND_TO_IMAGES.contains(&spec.id)
}

/// Hard rules that no chain, override or fallback may break. Security work must
/// never leave a vendor whose data handling the user has not vetted for it: no
/// DeepSeek (third-party API, per-token key), no Grok, no OpenCode Go (it hands each request to
/// one of several hosts) and no uncensored host.
pub fn allowed_for(task: TaskType, spec: &ModelSpec) -> bool {
    match task {
        TaskType::Security => !matches!(spec.provider, DeepSeek | Grok | OpenCodeGo | Oathbreaker | NanoGpt),
        _ => true,
    }
}
