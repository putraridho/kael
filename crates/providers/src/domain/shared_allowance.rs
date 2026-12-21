//! Plans whose allowance a provider's CLI shares with another product, so the plan meter also
//! moves when the person uses that product.

use kael_backend::ProviderId;

/// The product `provider` shares its plan allowance with on `plan`, if any. On ChatGPT Plus,
/// Pro and Business, ChatGPT and Codex draw from one allowance (OpenAI's Codex changelog,
/// 2026-12-14); Business is still called `team` in Codex's login.
pub fn shared_with(provider: ProviderId, plan: Option<&str>) -> Option<&'static str> {
    let plan = plan?.trim().to_ascii_lowercase();
    (provider == ProviderId::Codex && matches!(plan.as_str(), "plus" | "pro" | "team" | "business")).then_some("ChatGPT")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_shares_with_chatgpt_on_plus_pro_and_business_only() {
        for plan in ["plus", "Pro", "team", "business"] {
            assert_eq!(shared_with(ProviderId::Codex, Some(plan)), Some("ChatGPT"), "{plan}");
        }
        for plan in [Some("enterprise"), Some("edu"), Some("free"), None] {
            assert_eq!(shared_with(ProviderId::Codex, plan), None, "{plan:?}");
        }
        assert_eq!(shared_with(ProviderId::Claude, Some("pro")), None);
    }
}
