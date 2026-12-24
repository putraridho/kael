//! Oathbreaker (https://oathbreaker.ai). Its Claude Code setup (https://oathbreaker.ai/agents/claude-code,
//! read 2026-12-20): `ANTHROPIC_BASE_URL=https://oathbreaker.ai`, the key as a bearer token, and
//! every model of its price table with their windows (524K; 1M for GLM 5.3), the seven its
//! console's playground lists. Attached images are replaced with a note, because its models
//! read text only.

use super::{model, Host};
use kael_shared::ProviderId::Oathbreaker;
use crate::domain::model_table::Tier::{Everyday, Light, Top};

const K: u64 = 1_000;
const M: u64 = 1_000_000;

pub(super) const HOST: Host = Host {
    provider: Oathbreaker,
    name: "oathbreaker",
    label: "Oathbreaker",
    base_url: "https://oathbreaker.ai",
    key_setting: "OATHBREAKER_API_KEY",
    models: &[
        model(Oathbreaker, "oathbreaker/oathbreaker-glm-5.3", Top, M),
        model(Oathbreaker, "oathbreaker/oathbreaker-kimi-k3.1-pro", Top, 524 * K),
        model(Oathbreaker, "oathbreaker/oathbreaker-glm-5.3-flash", Everyday, M),
        model(Oathbreaker, "oathbreaker/oathbreaker-deepseek-v4.1-flash", Everyday, 524 * K),
        model(Oathbreaker, "oathbreaker/oathbreaker-deepseek-v4.1-flash-1214", Everyday, 524 * K),
        model(Oathbreaker, "oathbreaker/oathbreaker-deepseek-v4.1-flash-fast", Everyday, 524 * K),
        model(Oathbreaker, "oathbreaker/oathbreaker-qwen4-35b-a3b", Light, 524 * K),
    ],
    reads_images: &[],
    catalog: None,
};
