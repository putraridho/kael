//! Error classification.

use super::*;

    #[test]
    fn classifies_errors() {
        let b = backend();
        assert!(matches!(b.classify_error("You've hit your usage limit"), ErrorKind::Quota { .. }));
        assert_eq!(b.classify_error("unexpected status 401 Unauthorized: Missing bearer or basic authentication"), ErrorKind::Auth);
        assert_eq!(b.classify_error("Missing bearer token"), ErrorKind::Auth);
        assert_eq!(b.classify_error("weird"), ErrorKind::Other);
        let outside_git = "Not inside a trusted directory and --skip-git-repo-check was not specified.";
        assert_eq!(b.classify_error(outside_git), ErrorKind::UnusableHere);
        assert_eq!(b.classify_error("fatal: not a git repository"), ErrorKind::UnusableHere);
    }

    #[test]
    fn ordinary_text_with_401_inside_is_not_an_auth_failure() {
        let b = CodexBackend::codex();
        assert_eq!(b.classify_error("added 4012 rows to the table"), ErrorKind::Other);
        assert_eq!(b.classify_error("HTTP 401 Unauthorized"), ErrorKind::Auth);
    }

    #[test]
    fn a_free_plan_limit_on_one_model_leaves_the_others_and_says_when_it_resets() {
        let b = backend();
        let one_model = "You've hit your usage limit for GPT-6 Sol. Switch to another model now, or try again at 5:00 PM.";
        assert_eq!(b.classify_error(one_model), ErrorKind::ModelQuota { resets_at: Some("5:00 PM".into()) });
        let all = "You've hit your usage limit. Upgrade to Plus to continue using Codex (https://chatgpt.com/explore/plus), or try again at Dec 21st, 2026 9:00 AM.";
        assert_eq!(b.classify_error(all), ErrorKind::Quota { resets_at: Some("Dec 21st, 2026 9:00 AM".into()) });
    }

    #[test]
    fn a_plan_without_codex_in_the_cli_holds_the_whole_provider() {
        let b = backend();
        assert_eq!(b.classify_error("To use Codex with your ChatGPT plan, upgrade to Plus: https://chatgpt.com/explore/plus"), ErrorKind::PlanExcluded);
        assert_eq!(b.classify_error("unexpected status 429: {\"error\":{\"type\":\"usage_not_included\"}}"), ErrorKind::PlanExcluded);
        assert!(ErrorKind::PlanExcluded.unavailable());
    }
