//! Error classification.

use super::*;
use crate::infrastructure::gemini::gemini_cli::errors::inline_quota_notice;

    #[test]
    fn gemini_exit_41_stderr_is_auth() {
        assert_eq!(gemini().classify_error(GEMINI_AUTH_STDERR.trim()), ErrorKind::Auth);
    }

    #[test]
    fn untrusted_workspace_is_unusable_here() {
        let msg = "Gemini CLI is not running in a trusted directory. To proceed, either use `--skip-trust`, set the \
                   `GEMINI_CLI_TRUST_WORKSPACE=true` environment variable, or trust this directory in interactive mode.";
        assert_eq!(gemini().classify_error(msg), ErrorKind::UnusableHere);
        assert_eq!(gemini().classify_error("The workspace is not trusted"), ErrorKind::UnusableHere);
        assert_eq!(agy().classify_error("folder is not trusted"), ErrorKind::UnusableHere);
    }

    #[test]
    fn classifies_other_errors_and_common_ones() {
        assert_eq!(gemini().classify_error("segmentation fault"), ErrorKind::Other);
        let retired = "An unexpected critical error occurred: This client is no longer supported for Gemini Code Assist for individuals. To continue using Gemini, please migrate to the Antigravity suite of products: https://antigravity.google";
        assert_eq!(gemini().classify_error(retired), ErrorKind::Unsupported);
        assert_eq!(agy().classify_error(retired), ErrorKind::Unsupported);
        assert!(matches!(gemini().classify_error("You have hit your usage limit"), ErrorKind::Quota { .. }));
        assert_eq!(gemini().classify_error("RESOURCE_EXHAUSTED"), ErrorKind::Quota { resets_at: None });
        assert_eq!(reset_after("Your quota will reset after 59s"), Some("59s".into()));
        assert_eq!(reset_after("no hint here"), None);
    }

    #[test]
    fn auth_wording_must_say_the_login_failed_not_just_mention_authentication() {
        let b = GeminiBackend::gemini_cli();
        assert_eq!(b.classify_error("authenticate the user in the request handler"), ErrorKind::Other);
        assert_eq!(b.classify_error("the sign in page redirects twice"), ErrorKind::Other);
        assert_eq!(b.classify_error("Authentication failed: please sign in again"), ErrorKind::Auth);
    }

    #[test]
    fn third_party_quota_is_model_quota_with_reset_duration() {
        let old = "⚠ Third-party quota reached. Please switch to Gemini models or upgrade your subscription to increase your limits. Resets in 40h18m44s.";
        assert_eq!(
            agy().classify_error(old),
            ErrorKind::ModelQuota { resets_at: Some("40h18m44s".into()) }
        );
        let new = "⚠ 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. Resets in 3h37m33s.";
        assert_eq!(
            agy().classify_error(new),
            ErrorKind::ModelQuota { resets_at: Some("3h37m33s".into()) }
        );
        let first_party = "⚠ Usage limit reached. Resets in 2h15m.";
        assert_eq!(
            agy().classify_error(first_party),
            ErrorKind::Quota { resets_at: Some("in 2h15m".into()) }
        );
    }

    #[test]
    fn inline_quota_notice_matches_trailing_banners_and_ignores_prose_and_code_fences() {
        let new = "⚠ 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. Resets in 3h37m33s.";
        assert_eq!(inline_quota_notice(&format!("\n{new}\n")), Some(new));

        let mid_turn = format!("Now I'll stop the session and start it again.\n{new}\n\n");
        assert_eq!(inline_quota_notice(&mid_turn), Some(new));

        let in_fence = format!("Here is the banner:\n```\n{new}\n```");
        assert_eq!(inline_quota_notice(&in_fence), None);

        let quoted = format!("> {new}");
        assert_eq!(inline_quota_notice(&quoted), None);

        let followed_by_prose = format!("{new}\nLet me know if you want me to retry.");
        assert_eq!(inline_quota_notice(&followed_by_prose), None);

        let unrelated_warning = "⚠ Note: check your config before running.";
        assert_eq!(inline_quota_notice(unrelated_warning), None);
    }
