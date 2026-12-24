//! What each provider's probe decides from the facts it is given.

use crate::domain::availability::claude::{decide_claude, ClaudeLogin};
use crate::domain::availability::codex::{decide_codex, decode_base64url, parse_codex_login};
use crate::domain::availability::deepseek::decide_deepseek;
use crate::domain::availability::gemini::{decide_gemini, GeminiFacts};
use crate::domain::availability::grok::{decide_grok, GrokFacts};
use crate::domain::availability::State;


#[test]
fn claude_decisions() {
    let login = |logged_in, plan: Option<&str>| Some(ClaudeLogin { logged_in, plan: plan.map(String::from) });
    assert_eq!(decide_claude(false, login(true, None)).state, State::NotInstalled);
    assert_eq!(decide_claude(true, None).state, State::Unknown);
    assert_eq!(decide_claude(true, login(false, None)).state, State::NotLoggedIn);
    let a = decide_claude(true, login(true, Some("max_5x")));
    assert_eq!((a.state, a.plan.as_deref(), a.verified), (State::Ready, Some("max_5x"), true));
}


#[test]
fn deepseek_decisions() {
    assert_eq!(decide_deepseek(false, false, true).state, State::NotInstalled);
    assert_eq!(decide_deepseek(true, false, false).state, State::NoKey);
    assert_eq!(decide_deepseek(false, true, false).state, State::NoKey);
    let dsh = decide_deepseek(true, false, true);
    assert_eq!((dsh.state, dsh.plan.as_deref()), (State::Ready, Some("pay-per-token")));
    assert!(dsh.detail.contains("dsh"), "{}", dsh.detail);
    let claude = decide_deepseek(false, true, true);
    assert_eq!((claude.state, claude.plan.as_deref()), (State::Ready, Some("pay-per-token")));
    assert!(claude.detail.contains("claude"), "{}", claude.detail);
}


#[test]
fn codex_login_text() {
    assert_eq!(parse_codex_login(true, "Logged in using ChatGPT\n"), Some(true));
    assert_eq!(parse_codex_login(false, "Not logged in"), Some(false));
    assert_eq!(parse_codex_login(true, "Not logged in"), Some(false));
    assert_eq!(parse_codex_login(false, ""), Some(false));
    assert_eq!(parse_codex_login(true, "???"), None);
}

#[test]
fn base64url_decoding() {
    assert_eq!(decode_base64url("aGVsbG8").unwrap(), b"hello");
    assert_eq!(decode_base64url("aGVsbG8=").unwrap(), b"hello");
    assert_eq!(decode_base64url("Pz8_Pz8-").unwrap(), b"?????>");
    assert_eq!(decode_base64url("a$b"), None);
    assert_eq!(decode_base64url("").unwrap(), b"");
}


#[test]
fn codex_decisions() {
    let models = || Some(vec!["m1".to_string()]);
    assert_eq!(decide_codex(false, Some(true), None, None).state, State::NotInstalled);
    assert_eq!(decide_codex(true, None, None, None).state, State::Unknown);
    assert_eq!(decide_codex(true, Some(false), Some("plus"), models()).state, State::NotLoggedIn);
    let a = decide_codex(true, Some(true), Some("free"), models());
    assert_eq!((a.state, a.plan.as_deref(), a.models), (State::Ready, Some("free"), models()));
    assert_eq!(decide_codex(true, Some(true), None, Some(vec![])).models, None);
}


#[test]
fn gemini_decisions() {
    let installed = GeminiFacts { gemini_installed: true, ..Default::default() };
    assert_eq!(decide_gemini(GeminiFacts::default()).state, State::NotInstalled);
    assert_eq!(decide_gemini(installed).state, State::NotLoggedIn);
    for configured in [
        GeminiFacts { api_key_env: true, ..installed },
        GeminiFacts { settings_auth: true, ..installed },
        GeminiFacts { oauth_creds: true, ..installed },
        GeminiFacts { agy_installed: true, gemini_installed: false, agy_creds: true, ..Default::default() },
    ] {
        let a = decide_gemini(configured);
        assert_eq!((a.state, a.verified), (State::Ready, false));
    }
    assert_eq!(decide_gemini(GeminiFacts { oauth_creds: true, ..Default::default() }).state, State::NotInstalled);
}

#[test]
fn with_agy_installed_only_what_reaches_agy_counts() {
    let both = GeminiFacts { gemini_installed: true, agy_installed: true, ..Default::default() };
    for old_login in [GeminiFacts { oauth_creds: true, ..both }, GeminiFacts { settings_auth: true, ..both }] {
        let a = decide_gemini(old_login);
        assert_eq!(a.state, State::NotLoggedIn);
        assert!(a.detail.contains("agy"), "{}", a.detail);
    }
    let signed_in = decide_gemini(GeminiFacts { agy_creds: true, oauth_creds: true, ..both });
    assert_eq!((signed_in.state, signed_in.detail.as_str()), (State::Ready, "agy login"));
    assert_eq!(decide_gemini(GeminiFacts { api_key_env: true, ..both }).state, State::Ready, "an API key marks Gemini CLI ready");
    let agy_only_api_key = decide_gemini(GeminiFacts { agy_installed: true, api_key_env: true, ..Default::default() });
    assert_eq!(agy_only_api_key.state, State::NotLoggedIn, "API key without antigravity-oauth-token must not mark agy ready");
}


#[test]
fn grok_decisions() {
    assert_eq!(decide_grok(GrokFacts::default()).state, State::NotInstalled);
    assert_eq!(decide_grok(GrokFacts { real_binary: false, home_dir: true, api_key: true }).state, State::NotInstalled);
    assert_eq!(decide_grok(GrokFacts { real_binary: true, ..Default::default() }).state, State::NotLoggedIn);
    let a = decide_grok(GrokFacts { real_binary: true, home_dir: true, ..Default::default() });
    assert_eq!((a.state, a.verified), (State::Ready, false));
    let k = decide_grok(GrokFacts { real_binary: true, api_key: true, ..Default::default() });
    assert_eq!((k.state, k.verified), (State::Ready, false));
    assert!(k.detail.contains("XAI_API_KEY"), "{}", k.detail);
}

#[test]
fn a_grok_login_resting_on_its_folder_alone_needs_a_model_listing() {
    use crate::domain::availability::grok::{with_listing, GrokListing};
    let by_folder = || decide_grok(GrokFacts { real_binary: true, home_dir: true, ..Default::default() });
    let by_key = || decide_grok(GrokFacts { real_binary: true, api_key: true, ..Default::default() });

    let listed = with_listing(by_folder(), false, GrokListing::Listed(vec!["grok-4.7".into()]));
    assert_eq!((listed.state, listed.models), (State::Ready, Some(vec!["grok-4.7".to_string()])));

    let unlisted = with_listing(by_folder(), false, GrokListing::Unlisted);
    assert_eq!(unlisted.state, State::NotLoggedIn, "it ran and named no model: not a signed-in Grok CLI");
    assert!(unlisted.detail.contains("XAI_API_KEY"), "{}", unlisted.detail);

    assert_eq!(with_listing(by_folder(), false, GrokListing::NoAnswer).state, State::Unknown, "unverified providers stay out");
    assert_eq!(with_listing(by_key(), true, GrokListing::Unlisted).state, State::Unknown, "a key does not prove CLI compatibility");
    let missing = decide_grok(GrokFacts::default());
    assert_eq!(with_listing(missing.clone(), false, GrokListing::Unlisted), missing, "only a Ready answer is revised");
}
