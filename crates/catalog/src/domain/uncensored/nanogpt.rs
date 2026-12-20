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
use crate::domain::model_table::Tier::{Everyday, Light, Top};

const K: u64 = 1_000;
const M: u64 = 1_000_000;
/// The window of a model whose page gives none.
const ASSUMED: u64 = 128 * K;

pub(super) const HOST: Host = Host {
    name: "nanogpt",
    label: "NanoGPT",
    base_url: "https://api.nano-gpt.com/api",
    key_setting: "NANOGPT_API_KEY",
    models: &[
        model("nanogpt/yetalabs/kimi-k3.1-pro-abliterated", Top, ASSUMED),
        model("nanogpt/astorias/kimi-k3.1-pro-uncensored", Top, ASSUMED),
        model("nanogpt/obliteratus/kimi-k3.1-pro-obliterated", Top, ASSUMED),
        model("nanogpt/lyber/kimi-k3.1-pro-abliterated", Top, M),
        model("nanogpt/z-ai/glm-5.3-uncensored", Top, ASSUMED),
        model("nanogpt/z-ai/glm-5.3-abliterated", Top, ASSUMED),
        model("nanogpt/abliteration-ai/abliterated-model-large-v2", Top, ASSUMED),
        model("nanogpt/abliteration-ai/abliterated-model-large", Top, ASSUMED),
        model("nanogpt/deepseek/deepseek-v4.1-flash-uncensored", Everyday, M),
        model("nanogpt/deepseek/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model("nanogpt/deepseek/deepseek-v4.1-flash-1214-abliterated", Everyday, ASSUMED),
        model("nanogpt/deepseek/deepseek-v4.1-flash-1017-uncensored", Everyday, ASSUMED),
        model("nanogpt/openuncensored/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model("nanogpt/dealignai/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model("nanogpt/heabsy/deepseek-v4.1-flash-1214-uncensored", Everyday, ASSUMED),
        model("nanogpt/lyber/deepseek-v4.1-flash-1214-abliterated", Everyday, ASSUMED),
        model("nanogpt/jcartu/deepseek-v4.1-flash-1017-abliterated-lossless-csf", Everyday, ASSUMED),
        model("nanogpt/z-ai/glm-5.3-flash-uncensored", Everyday, ASSUMED),
        model("nanogpt/z-ai/glm-5.3-flash-abliterated", Everyday, ASSUMED),
        model("nanogpt/z-ai/glm-5.3-flash-apex-abliterated", Everyday, ASSUMED),
        model("nanogpt/routerhub/glm-5.3-flash-uncensored-roleplay", Everyday, ASSUMED),
        model("nanogpt/abliteration-ai/abliterated-model-large-flash-v2", Everyday, ASSUMED),
        model("nanogpt/abliteration-ai/abliterated-model-large-flash", Everyday, ASSUMED),
        model("nanogpt/abliteration-ai/abliterated-model", Everyday, ASSUMED),
        model("nanogpt/lyber/ergo-abliterated", Everyday, ASSUMED),
        model("nanogpt/xiaomi/mimo-v2.6-flash-uncensored", Everyday, ASSUMED),
        model("nanogpt/xiaomi/mimo-v2.6-flash-abliterated", Everyday, ASSUMED),
        model("nanogpt/qwen/qwen3.8-27b-uncensored", Everyday, ASSUMED),
        model("nanogpt/heabsy/qwen3.8-27b-uncensored-fast", Everyday, ASSUMED),
        model("nanogpt/nodecode/cyber-v1", Everyday, ASSUMED),
        model("nanogpt/heabsy/cyberheabsy", Everyday, ASSUMED),
        model("nanogpt/venice-uncensored", Everyday, ASSUMED),
        model("nanogpt/GLM-4.6-Derestricted-v5", Everyday, ASSUMED),
        model("nanogpt/huihui-ai/DeepSeek-R1-Distill-Llama-70B-abliterated", Everyday, ASSUMED),
        model("nanogpt/huihui-ai/Llama-3.3-70B-Instruct-abliterated", Everyday, ASSUMED),
        model("nanogpt/huihui-ai/DeepSeek-R1-Distill-Qwen-32B-abliterated", Everyday, ASSUMED),
        model("nanogpt/huihui-ai/Qwen2.5-32B-Instruct-abliterated", Everyday, ASSUMED),
        model("nanogpt/failspy/Meta-Llama-3-70B-Instruct-abliterated-v3.5", Everyday, ASSUMED),
        model("nanogpt/qwen/qwen4-35b-a3b-abliterated", Light, ASSUMED),
        model("nanogpt/qwen/qwen4-35b-a3b-uncensored", Light, ASSUMED),
        model("nanogpt/dealignai/qwen4-35b-a3b-abliterated", Light, ASSUMED),
        model("nanogpt/heabsy/qwen4-35b-a3b-unc-fast", Light, ASSUMED),
        model("nanogpt/routerhub/qwen4-abliterated", Light, ASSUMED),
        model("nanogpt/routerhub/qwen4-uncensored-roleplay", Light, ASSUMED),
        model("nanogpt/Gemma-4-31B-Gembrain-uncensored-heretic", Light, ASSUMED),
        model("nanogpt/Gemma-4-31B-SDFT-Heretic-RP", Light, ASSUMED),
        model("nanogpt/Gemma-4-31B-Cognitive-Unshackled", Light, ASSUMED),
        model("nanogpt/gemma-4-26b-a4b-it-chimeraxheretic", Light, ASSUMED),
        model("nanogpt/routerhub/gemma-4-26b-uncensored", Light, ASSUMED),
        model("nanogpt/xtools-at/deepseek-v4-pro-qwen3.5-9b-uncensored-heretic", Light, ASSUMED),
        model("nanogpt/aion-labs/aion-rp-llama-3.1-8b", Light, ASSUMED),
        model("nanogpt/mlabonne/NeuralDaredevil-8B-abliterated", Light, ASSUMED),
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
