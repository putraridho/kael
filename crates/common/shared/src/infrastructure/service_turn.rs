//! Turns that the `claude` CLI runs for another service (DeepSeek, OpenCode Go, NanoGPT, Oathbreaker), seen from
//! a program such a turn starts: Kael's own delegate server and the workers it starts must get out of
//! it again, or a Claude worker would run at that service.

/// Set on such a turn: the address `claude` was given, then the names of the variables that point it
/// there, with spaces between them.
pub const TURN_VAR: &str = "KAEL_SERVICE_TURN";

const ADDRESS: &str = "ANTHROPIC_BASE_URL";

/// Set on such a turn when the shell alone says that the person's Claude is a company gateway or a
/// cloud. The turn takes that away, so a Claude worker would go to Anthropic instead.
pub const CLAUDE_ELSEWHERE_VAR: &str = "KAEL_CLAUDE_ELSEWHERE";

/// Whether what `lookup` reads sends Claude Code to a gateway or a cloud.
pub fn claude_elsewhere(lookup: &dyn Fn(&str) -> Option<String>) -> bool {
    const CLOUDS: [&str; 7] = ["ANTHROPIC_AWS", "ANTHROPIC_GOOGLE_CLOUD", "BEDROCK", "FOUNDRY", "GATEWAY", "MANTLE", "VERTEX"];
    let set = |name: &str| lookup(name).is_some_and(|value| !["", "0", "false"].contains(&value.trim()));
    let gateway = lookup(ADDRESS).is_some_and(|address| !["", "https://api.anthropic.com"].contains(&address.trim().trim_end_matches('/')));
    set(CLAUDE_ELSEWHERE_VAR) || set("ANTHROPIC_UNIX_SOCKET") || gateway || CLOUDS.iter().any(|cloud| set(&format!("CLAUDE_CODE_USE_{cloud}")))
}

/// The value of [`TURN_VAR`] for a turn at `address` that sets the variables `names`.
pub fn mark<'a>(address: &'a str, names: impl IntoIterator<Item = &'a str>) -> String {
    std::iter::once(address).chain(names).collect::<Vec<_>>().join(" ")
}

/// The variables a program started by such a turn has to drop, from what `lookup` finds in its
/// environment: none unless it is in one, and only the mark once `claude` was pointed somewhere else
/// since.
fn to_drop(lookup: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let Some(mark) = lookup(TURN_VAR) else { return Vec::new() };
    let mut words = mark.split(' ').map(String::from);
    let address = words.next();
    let mut names = vec![TURN_VAR.to_string()];
    if lookup(ADDRESS) == address {
        names.extend(words);
    }
    names
}

/// Get this process out of the service's turn that started it. Call before any thread reads the
/// environment.
pub(super) fn leave() {
    for name in to_drop(&|name| std::env::var(name).ok()) {
        std::env::remove_var(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gateway_or_cloud_that_the_shell_names_is_told_from_anthropic() {
        let elsewhere = |name: &'static str, value: &'static str| claude_elsewhere(&move |n: &str| (n == name).then(|| value.to_string()));
        let clouds = ["ANTHROPIC_AWS", "ANTHROPIC_GOOGLE_CLOUD", "BEDROCK", "FOUNDRY", "GATEWAY", "MANTLE", "VERTEX"];
        for cloud in clouds {
            assert!(claude_elsewhere(&|name| (name == format!("CLAUDE_CODE_USE_{cloud}")).then(|| "true".into())), "{cloud}");
        }
        for (name, value) in [(ADDRESS, "https://gateway.example"), ("ANTHROPIC_UNIX_SOCKET", "/run/gateway.sock"), (CLAUDE_ELSEWHERE_VAR, "1")] {
            assert!(elsewhere(name, value), "{name}");
        }
        for (name, value) in [(ADDRESS, ""), (ADDRESS, "https://api.anthropic.com/"), ("CLAUDE_CODE_USE_BEDROCK", "0"), ("ANTHROPIC_API_KEY", "k")] {
            assert!(!elsewhere(name, value), "{name}={value}");
        }
    }

    #[test]
    fn a_program_that_a_services_turn_starts_drops_what_points_there_and_nothing_else() {
        let turn = mark("http://127.0.0.1:1", ["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"]);
        let env = |address: &'static str, turn: Option<String>| {
            move |name: &str| match name {
                TURN_VAR => turn.clone(),
                "ANTHROPIC_BASE_URL" => Some(address.to_string()),
                _ => Some("set".to_string()),
            }
        };
        assert_eq!(to_drop(&env("http://127.0.0.1:1", Some(turn.clone()))), [TURN_VAR, "ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"]);
        assert_eq!(to_drop(&env("https://gateway.example", Some(turn))), [TURN_VAR], "another address is somebody's own");
        assert!(to_drop(&env("https://gateway.example", None)).is_empty(), "outside such a turn nothing changes");
    }
}
