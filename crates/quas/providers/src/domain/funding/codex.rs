//! How Codex is signed in, from `auth.json` metadata. Pure rules; the file itself is read by
//! the adapter.

use super::Access;

/// How Codex is signed in, from `auth.json` metadata. Never the credential itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexAuth {
    ChatGpt,
    ApiKey,
    Missing,
}

/// The facts of Codex: `auth` is the sign-in kind seen in `auth.json`. The backend the CLI is
/// configured for (`model_provider`, a base URL) is not consulted.
pub fn codex_access(auth: CodexAuth) -> Access {
    Access {
        custom_endpoint: false,
        api_key: auth == CodexAuth::ApiKey,
        login: auth == CodexAuth::ChatGpt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::funding::Funding;

    #[test]
    fn auth_mode_decides_the_funding() {
        let funding = |auth| Funding::from_access(codex_access(auth));
        assert_eq!(funding(CodexAuth::ChatGpt), Funding::Login);
        assert_eq!(funding(CodexAuth::ApiKey), Funding::ApiKey);
        assert_eq!(funding(CodexAuth::Missing), Funding::Unknown);
    }
}
