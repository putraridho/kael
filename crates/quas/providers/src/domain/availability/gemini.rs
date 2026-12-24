//! The Gemini probe: two CLIs (`gemini`, `agy`) and several ways of being signed in.

use super::{avail, Availability, State};
use kael_backend::ProviderId;

/// Everything the Gemini decision needs. Two CLIs serve it (`gemini` and `agy`), and
/// each has several ways of being signed in, so the facts are listed rather than
/// computed in the decision.
#[derive(Debug, Clone, Copy, Default)]
pub struct GeminiFacts {
    pub gemini_installed: bool,
    pub agy_installed: bool,
    /// An API-key or Vertex/Code Assist variable in the environment (`gemini::AUTH_ENV_VARS`).
    pub api_key_env: bool,
    /// `~/.gemini/settings.json` names an auth type.
    pub settings_auth: bool,
    /// Cached OAuth login, `~/.gemini/oauth_creds.json`.
    pub oauth_creds: bool,
    /// The agy OAuth token file `~/.gemini/antigravity-cli/antigravity-oauth-token` exists and is non-empty.
    pub agy_creds: bool,
}

/// Which sign-in was found, for the detail line. With `agy` installed, `agy` requires its
/// own OAuth credentials (`agy login`); an API key in the environment only marks Gemini CLI
/// ready when `gemini` is installed, so `agy` is never treated as OAuth-ready without
/// `antigravity-oauth-token`.
pub fn gemini_auth_source(f: &GeminiFacts) -> Option<&'static str> {
    if f.agy_installed {
        if f.agy_creds {
            return Some("agy login");
        }
        return (f.gemini_installed && f.api_key_env).then_some("API key in environment");
    }
    let signs = [
        (f.api_key_env, "API key in environment"),
        (f.settings_auth, "auth type set in ~/.gemini/settings.json"),
        (f.oauth_creds, "cached OAuth login"),
    ];
    signs.into_iter().find_map(|(present, what)| present.then_some(what))
}

pub fn decide_gemini(f: GeminiFacts) -> Availability {
    let id = ProviderId::Gemini;
    if !f.gemini_installed && !f.agy_installed {
        return avail(id, State::NotInstalled, "neither `gemini` nor `agy` found on PATH");
    }
    match gemini_auth_source(&f) {
        Some(source) => avail(id, State::Ready, source),
        None if f.agy_installed => avail(id, State::NotLoggedIn, "`agy` is not logged in: run `agy` once and sign in"),
        None => avail(id, State::NotLoggedIn, "no API key, settings auth type or login found (`gemini` exits 41 without auth)"),
    }
}
