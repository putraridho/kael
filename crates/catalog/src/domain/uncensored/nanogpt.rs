//! NanoGPT (https://nano-gpt.com). Its Messages endpoint is `https://api.nano-gpt.com/api/v1/messages`,
//! taking the key as `x-api-key` or a bearer token (https://docs.nano-gpt.com/api-reference/endpoint/messages,
//! read 2026-12-20). The models are every one on its uncensored list
//! (https://nano-gpt.com/use-cases/uncensored-ai, read 2026-12-20), plus the DeepSeek V4.1 Flash
//! uncensored builds its text-model directory lists (https://nano-gpt.com/models/text). Those
//! pages give few windows: the two they give are used, and every other model is assumed at 128K,
//! so a long session is refused rather than cut by a smaller one. The models said to take images
//! are the ones those pages say so of; any other is treated as text only. The rest of NanoGPT's
//! catalog comes from its model list (https://docs.nano-gpt.com/api-reference/endpoint/models,
//! read 2026-12-20), which needs no key and gives each model's window, price and whether it
//! takes images (`capabilities.vision`).

use super::{model, Host};
use kael_shared::ProviderId::NanoGpt;
use crate::domain::model_table::Tier::{Everyday, Light, Top};

const K: u64 = 1_000;
const M: u64 = 1_000_000;
/// The window of a model whose page gives none.
const ASSUMED: u64 = 128 * K;

pub(super) const HOST: Host = Host {
    provider: NanoGpt,
    name: "nanogpt",
    label: "NanoGPT",
    base_url: "https://api.nano-gpt.com/api",
    key_setting: "NANOGPT_API_KEY",
    models: &[
        model(NanoGpt, "nanogpt/yetalabs/kimi-k3.1-pro-abliterated", Top, ASSUMED),
        model(NanoGpt, "nanogpt/astorias/kimi-k3.1-pro-uncensored", Top, ASSUMED),
        model(NanoGpt, "nanogpt/obliteratus/kimi-k3.1-pro-obliterated", Top, ASSUMED),
        model(NanoGpt, "nanogpt/lyber/kimi-k3.1-pro-abliterated", Top, M),
        model(NanoGpt, "nanogpt/z-ai/glm-5.3-uncensored", Top, ASSUMED),
        model(NanoGpt, "nanogpt/z-ai/glm-5.3-abliterated", Top, ASSUMED),
        model(NanoGpt, "nanogpt/abliteration-ai/abliterated-model-large-v2", Top, ASSUMED),
        model(NanoGpt, "nanogpt/abliteration-ai/abliterated-model-large", Top, ASSUMED),
        model(NanoGpt, "nanogpt/deepseek/deepseek-v4.1-flash-uncensored", Everyday, M),
        model(NanoGpt, "nanogpt/deepseek/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/deepseek/deepseek-v4.1-flash-1214-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/deepseek/deepseek-v4.1-flash-1017-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/openuncensored/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/dealignai/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/heabsy/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/lyber/deepseek-v4.1-flash-1214-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/jcartu/deepseek-v4.1-flash-1017-abliterated-lossless-csf", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/z-ai/glm-5.3-flash-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/z-ai/glm-5.3-flash-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/z-ai/glm-5.3-flash-apex-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/routerhub/glm-5.3-flash-uncensored-roleplay", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/abliteration-ai/abliterated-model-large-flash-v2", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/abliteration-ai/abliterated-model-large-flash", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/abliteration-ai/abliterated-model", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/lyber/ergo-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/xiaomi/mimo-v2.6-flash-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/xiaomi/mimo-v2.6-flash-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/qwen/qwen3.8-27b-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/heabsy/qwen3.8-27b-uncensored-fast", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/nodecode/cyber-v1", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/heabsy/cyberheabsy", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/venice-uncensored", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/GLM-4.6-Derestricted-v5", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/huihui-ai/DeepSeek-R1-Distill-Llama-70B-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/huihui-ai/Llama-3.3-70B-Instruct-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/huihui-ai/DeepSeek-R1-Distill-Qwen-32B-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/huihui-ai/Qwen2.5-32B-Instruct-abliterated", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/failspy/Meta-Llama-3-70B-Instruct-abliterated-v3.5", Everyday, ASSUMED),
        model(NanoGpt, "nanogpt/qwen/qwen4-35b-a3b-abliterated", Light, ASSUMED),
        model(NanoGpt, "nanogpt/qwen/qwen4-35b-a3b-uncensored", Light, ASSUMED),
        model(NanoGpt, "nanogpt/dealignai/qwen4-35b-a3b-abliterated", Light, ASSUMED),
        model(NanoGpt, "nanogpt/heabsy/qwen4-35b-a3b-unc-fast", Light, ASSUMED),
        model(NanoGpt, "nanogpt/routerhub/qwen4-abliterated", Light, ASSUMED),
        model(NanoGpt, "nanogpt/routerhub/qwen4-uncensored-roleplay", Light, ASSUMED),
        model(NanoGpt, "nanogpt/Gemma-4-31B-Gembrain-uncensored-heretic", Light, ASSUMED),
        model(NanoGpt, "nanogpt/Gemma-4-31B-SDFT-Heretic-RP", Light, ASSUMED),
        model(NanoGpt, "nanogpt/Gemma-4-31B-Cognitive-Unshackled", Light, ASSUMED),
        model(NanoGpt, "nanogpt/gemma-4-26b-a4b-it-chimeraxheretic", Light, ASSUMED),
        model(NanoGpt, "nanogpt/routerhub/gemma-4-26b-uncensored", Light, ASSUMED),
        model(NanoGpt, "nanogpt/xtools-at/deepseek-v4-pro-qwen3.5-9b-uncensored-heretic", Light, ASSUMED),
        model(NanoGpt, "nanogpt/aion-labs/aion-rp-llama-3.1-8b", Light, ASSUMED),
        model(NanoGpt, "nanogpt/mlabonne/NeuralDaredevil-8B-abliterated", Light, ASSUMED),
    ],
    reads_images: &[
        "nanogpt/yetalabs/kimi-k3.1-pro-abliterated",
        "nanogpt/astorias/kimi-k3.1-pro-uncensored",
        "nanogpt/obliteratus/kimi-k3.1-pro-obliterated",
        "nanogpt/deepseek/deepseek-v4.1-flash-uncensored",
        "nanogpt/deepseek/deepseek-v4.1-flash-1214-uncensored",
        "nanogpt/deepseek/deepseek-v4.1-flash-1214-abliterated",
        "nanogpt/deepseek/deepseek-v4.1-flash-1017-uncensored",
    ],
    catalog: Some("https://api.nano-gpt.com/api/v1/models?detailed=true"),
};
