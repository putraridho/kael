//! Where an uncensored-mode turn goes: its model names a built-in host
//! ([`kael_catalog::domain::uncensored`]), and the `claude` CLI is pointed at that host's
//! address with that host's key, the way DeepSeek's `claude` fallback is pointed at DeepSeek
//! ([`kael_backend::infrastructure::select::deepseek_env`]).

use kael_catalog::domain::uncensored::{key_of, split};
use kael_shared::infrastructure::env_file as envfile;

/// Where a turn goes when its host or key is missing: a local port nothing listens on, so the
/// `claude` CLI fails at once and neither the prompt nor the user's own Claude login leaves the
/// machine. Kael refuses such a turn before it starts; this is the backstop.
pub const NOWHERE_URL: &str = "http://127.0.0.1:9";

/// [`route_with`] reading keys from the environment or `~/.kael.env`; the
/// [`kael_backend::infrastructure::claude::claude_cli::Route`] of uncensored turns.
pub fn route(model: &str) -> (String, Vec<(String, String)>) {
    route_with(model, &envfile::lookup)
}

/// The host's own model id and the environment that sends the turn to its host. The key goes
/// only to that host's address. Every model slot Claude Code fills on its own (its background
/// "haiku" calls included) is the picked model, so the host is never asked for a Claude model,
/// and Claude Code's nonessential traffic is off.
pub fn route_with(model: &str, lookup: &dyn Fn(&str) -> Option<String>) -> (String, Vec<(String, String)>) {
    let (url, key, id) = match split(model) {
        Some((host, id)) => match key_of(host, lookup) {
            Some(key) => (host.base_url, key, id),
            None => (NOWHERE_URL, "no-key".to_string(), id),
        },
        None => (NOWHERE_URL, "no-key".to_string(), model),
    };
    let mut env = vec![
        ("ANTHROPIC_BASE_URL".to_string(), url.to_string()),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), key.clone()),
        ("ANTHROPIC_API_KEY".to_string(), key),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_string(), "1".to_string()),
    ];
    for slot in ["ANTHROPIC_MODEL", "ANTHROPIC_DEFAULT_OPUS_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL", "ANTHROPIC_SMALL_FAST_MODEL"] {
        env.push((slot.to_string(), id.to_string()));
    }
    (id.to_string(), env)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    #[test]
    fn a_turn_goes_to_its_hosts_address_with_that_hosts_key_only() {
        let lookup = |n: &str| match n {
            "NANOGPT_API_KEY" => Some("sk-nano".to_string()),
            "OATHBREAKER_API_KEY" => Some("sk-oath".to_string()),
            "DEEPSEEK_API_KEY" => Some("sk-deep".to_string()),
            _ => None,
        };
        let (id, env) = route_with("nanogpt/z-ai/glm-5.3-uncensored", &lookup);
        assert_eq!(id, "z-ai/glm-5.3-uncensored");
        assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some("https://api.nano-gpt.com/api"));
        assert_eq!(get(&env, "ANTHROPIC_AUTH_TOKEN"), Some("sk-nano"));
        assert_eq!(get(&env, "ANTHROPIC_API_KEY"), Some("sk-nano"));
        assert!(env.iter().all(|(_, v)| v != "sk-oath" && v != "sk-deep"), "no other key goes along: {env:?}");
        for slot in ["ANTHROPIC_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL", "ANTHROPIC_SMALL_FAST_MODEL"] {
            assert_eq!(get(&env, slot), Some("z-ai/glm-5.3-uncensored"), "{slot}");
        }
        let (id, env) = route_with("oathbreaker/oathbreaker-glm-5.3", &lookup);
        assert_eq!(id, "oathbreaker-glm-5.3");
        assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some("https://oathbreaker.ai"));
        assert_eq!(get(&env, "ANTHROPIC_AUTH_TOKEN"), Some("sk-oath"));
    }

    #[test]
    fn without_its_key_a_turn_goes_nowhere() {
        let (_, env) = route_with("nanogpt/z-ai/glm-5.3-uncensored", &|_| None);
        assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some(NOWHERE_URL));
        let (_, env) = route_with("venice/venice-uncensored", &|_| Some("sk".to_string()));
        assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some(NOWHERE_URL), "an unknown host gets no key and no address");
        assert_eq!(get(&env, "ANTHROPIC_API_KEY"), Some("no-key"));
    }
}
