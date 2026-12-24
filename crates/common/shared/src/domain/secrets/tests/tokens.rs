use super::*;

macro_rules! prefix_test {
    ($name:ident, $prefix:literal) => {
        #[test]
        fn $name() {
            assert_eq!(redact(concat!("before ", $prefix, "abcdefghijklmnopqrstuvwx", " after")).text, "before [REDACTED:api-key] after");
        }
    };
}

prefix_test!(xai_key, "xai-");
prefix_test!(stripe_live_key, "sk_live_");
prefix_test!(stripe_test_key, "sk_test_");
prefix_test!(stripe_restricted_key, "rk_live_");
prefix_test!(gitlab_key, "glpat-");
prefix_test!(hugging_face_key, "hf_");
prefix_test!(npm_key, "npm_");
prefix_test!(google_oauth_key, "ya29.");

#[test]
fn basic_authorization_is_masked() {
    assert_eq!(redact("Authorization: Basic dXNlcjpwYXNz").text, "Authorization: Basic [REDACTED:bearer-token]");
    assert_eq!(redact("Authorization: Bearer abcdef123456").text, "Authorization: Bearer [REDACTED:bearer-token]");
    assert!(redact("Basic principles are useful").is_clean());
}

#[test]
fn google_key_before_non_key_character_is_masked_without_suffix() {
    let key = "AIzaSyA-abcdefghijklmnopqrstuvwxyz01234";
    assert_eq!(key.len(), 39);
    assert_eq!(redact(&format!("{key}/path")).text, "[REDACTED:google-key]/path");
    assert!(redact(&format!("{key}A")).is_clean());
}

#[test]
fn a_token_after_an_equals_sign_is_blanked_whatever_the_variable_is_called() {
    for text in ["OPENAI_KEY=sk-proj-abcdefghijklmnopqrstuvwxyz0123", "GH_PAT=ghp_abcdefghijklmnopqrstuvwxyz0123456789"] {
        let r = redact(text);
        assert!(!r.text.contains("sk-proj") && !r.text.contains("ghp_"), "{}", r.text);
        assert!(r.text.starts_with(text.split('=').next().unwrap()), "the name stays: {}", r.text);
    }
}

#[test]
fn well_known_token_shapes_are_found() {
    let cases: [(&str, SecretKind); 8] = [
        ("key sk-ant-api03-abcdefghijklmnopqrstuvwx end", SecretKind::AnthropicKey),
        ("sk-proj-abcdefghijklmnopqrstuvwxyz012345", SecretKind::OpenAiStyleKey),
        ("token ghp_abcdefghijklmnopqrstuvwxyz0123456789", SecretKind::GithubToken),
        ("id AKIAABCDEFGHIJKLMNOP.", SecretKind::AwsAccessKey),
        ("xoxb-1234567890-abcdefghij", SecretKind::SlackToken),
        ("AIzaSyA-abcdefghijklmnopqrstuvwxyz01234", SecretKind::GoogleKey),
        (concat!("eyJhbGciOiJIUzI1NiJ9.", "eyJzdWIiOiIxMjM0NTY3ODkwIn0.", "abcdefghij"), SecretKind::Jwt),
        ("Authorization: Bearer abcdef0123456789abcdef", SecretKind::BearerToken),
    ];
    for (text, kind) in cases {
        assert_eq!(kinds(text), vec![kind], "{text}");
    }
}

#[test]
fn a_token_is_found_with_a_path_or_a_mark_around_it() {
    let github = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let claude = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz";
    let hidden = |text: &str| crate::domain::redact::redact(text);
    for (text, safe) in [
        (format!("git clone https://{github}@github.com/o/r.git"), "git clone https://[REDACTED]@github.com/o/r.git"),
        ("https://glpat-abcdefghij1234567890@gitlab.com/o".to_string(), "https://[REDACTED]@gitlab.com/o"),
        (format!("cat /tmp/{claude}/x.txt"), "cat /tmp/[REDACTED]/x.txt"),
        (format!("_{claude}_ and +{claude}"), "_[REDACTED]_ and +[REDACTED]"),
        ("see /w/npm_AbCdEfGhIjKlMnOpQrStUvWxYz0123456789".into(), "see /w/[REDACTED]"),
    ] {
        assert_eq!(hidden(&text), safe, "{text}");
    }
    for plain in ["src/npm_package_config_loader.rs", "lib/hf_transformers_loader_v2.py", "a/sk-learn-pipelines-example-2", "x=/usr/lib/node_modules", "a+b=c/d"] {
        assert_eq!(hidden(plain), plain);
    }
}

#[test]
fn a_name_in_a_path_that_starts_like_a_token_stays() {
    for text in [
        "tests/fixtures/sk_test_payment_intent.json",
        "src/sk_live_payments_handler_v2.rs",
        "docs/ghp_token_rotation_runbook.md",
        "docs/glpat-rotation-guide-2.md",
        "origin/ghs_installation_token_cache_fix",
        "/data/hf_Llama-3.1-8B-Instruct/",
        "node_modules/npm_config_loader_for_tests",
    ] {
        assert!(redact(text).is_clean(), "{}", redact(text).text);
    }
    // Made up, and put together here: a scanner for real keys would stop at them whole.
    let deepseek = format!("sk-{}", "0123456789abcdef".repeat(2));
    let hugging_face = format!("/w/hf_{}", "AbCdEfGhIjKlMnOpQ".repeat(2));
    for text in [format!("+{deepseek}"), format!("https://x/v1/{deepseek}/models"), format!("a/sk_live_{}", "51HabcDEF234567890abcd"), hugging_face] {
        assert!(!redact(&text).is_clean(), "{text}");
    }
    let bearer = "Authorization: Bearer ab12cd34ef56/sk_live_aaaaaaaa1aaaaaaaaaaa/restofsecret99";
    assert_eq!(redact(bearer).text, "Authorization: Bearer [REDACTED:bearer-token]");
}
