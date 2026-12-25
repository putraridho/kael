//! Code-mode routing: which tier a turn needs, from Jev's signals and the security keywords.

use serde_json::{json, Value};

use crate::domain::routing_image::RoutingImage;
use crate::domain::security::{security_level, Security};
use crate::domain::thresholds::{CODE_EDIT_P, CODE_SECURITY_P};
use crate::domain::want::{worker_alias, CodeWant};

use crate::application::wire::{decode_choice, decode_noul};

use super::questions::*;
use super::Router;

impl Router {
    /// Which model an orchestrated worker's task needs (Sonnet, or Haiku for a read-only
    /// lookup when enabled), judged by Jev from the worker's own prompt with the same
    /// signals as code mode (security review, reasoning, edits) but not its keyword lists.
    /// `None` when Jev is unavailable: the planner's own choice then stands.
    pub async fn worker_want(&self, task: &str, allow_opus: bool) -> Option<(&'static str, String, Value)> {
        let want = self.code_want_judged(task, "", 1, false, None, &[]).await;
        if want.signals.is_null() {
            return None;
        }
        let alias = worker_alias(want.tier, &want.signals, self.worker_cheap, allow_opus);
        Some((alias, want.reason, want.signals.to_json()))
    }


    /// Code-mode tier for one turn, before session stickiness: 1 mid or 2 strong.
    /// Code mode never uses the cheap model: across five repos Haiku explanations
    /// held up ~85% at every Jev confidence, so no cutoff could sort out its misses,
    /// and per-model prompt caches make its savings small in a coding session.
    /// Strong security signals, security questions without keywords (Jev
    /// `security_review`), confident reasoning, and edits to auth code → strong;
    /// everything else → mid. If Jev is unavailable, returns `fallback`.
    ///
    /// Every question is asked in ONE Jev request: the tier, `needs_changes`,
    /// `security_review` and, when a top tier is set, `very_hard`, which only a turn headed
    /// to the strong model uses. One round trip instead of three plus a fourth in series.
    pub async fn code_want(&self, request: &str, recent_context: &str, fallback: usize) -> CodeWant {
        self.code_want_seeing(request, recent_context, fallback, &[]).await
    }

    /// [`Router::code_want`] with pictures Jev reads too; which turns send them is
    /// `domain::routing_image`'s call.
    pub async fn code_want_seeing(&self, request: &str, recent_context: &str, fallback: usize, images: &[RoutingImage]) -> CodeWant {
        self.code_want_judged(request, recent_context, fallback, true, self.top_threshold, images).await
    }

    /// `keywords` false ignores the security keyword lists and relies on Jev's own
    /// judgments. An orchestrated worker's task is a long brief the planner wrote, full
    /// of incidental words ("no unsafe code", "don't leak the lock", "audit"): on the
    /// three workers of a concurrency redesign the keyword rule tagged every one
    /// security-sensitive, which under a Fable planner means three Opus workers.
    /// `top`: the `very_hard` cutoff for tier 3, or `None` to stay at tiers 1-2.
    async fn code_want_judged(&self, request: &str, recent_context: &str, fallback: usize, keywords: bool, top: Option<f64>, images: &[RoutingImage]) -> CodeWant {
        let security = if keywords { security_level(request) } else { Security::None };
        let strong_keywords = security == Security::Strong;
        if !self.ts.configured() {
            return if strong_keywords {
                strong_security_want()
            } else {
                local_fallback_want(request, security, self.cheap_threshold, fallback, "not configured")
            };
        }
        let mut questions = serde_json::Map::new();
        if !strong_keywords {
            questions.insert(Q_TIER.into(), code_tier_question());
            questions.insert(Q_EDIT.into(), needs_changes_question());
            questions.insert(Q_SECURITY.into(), security_review_question());
        }
        if top.is_some() {
            questions.insert(Q_HARD.into(), very_hard_question());
        }
        if questions.is_empty() {
            return strong_security_want();
        }
        let judged = tokio::time::timeout(self.jev_timeout, self.ts.ask_many_seeing(request_state(request, recent_context), Value::Object(questions), images)).await;
        let answers = match judged {
            Ok(Ok(answers)) => Ok(answers),
            Ok(Err(e)) => Err(format!("{e:#}")),
            Err(_) => Err(format!("timed out after {} ms", self.jev_timeout.as_millis())),
        };
        let want = if strong_keywords {
            strong_security_want()
        } else {
            match answers.as_ref().map_err(Clone::clone).and_then(|a| tier_want(a, security, self.strong_threshold).map_err(|e| format!("{e:#}"))) {
                Ok(want) => want,
                Err(why) => return local_fallback_want(request, security, self.cheap_threshold, fallback, &why),
            }
        };
        match (top, answers.ok().and_then(|a| decode_noul(&a, Q_HARD).ok())) {
            (Some(cutoff), Some(hard_p)) if want.tier == 2 => with_hard_p(want, hard_p, cutoff),
            _ => want,
        }
    }
}

/// A request the security keywords mark as strong: the strong model, whatever Jev says.
fn strong_security_want() -> CodeWant {
    CodeWant { tier: 2, confident: true, security: true, reason: "security-sensitive".into(), signals: json!({ "security": "strong" }).into() }
}

/// Offline fallback when Jev is unconfigured or unavailable: classify with `local_judge::judge()`
/// instead of blindly returning `fallback`, keeping `signals` null so callers can tell Jev did not answer.
fn local_fallback_want(request: &str, security: Security, cheap_threshold: f64, fallback: usize, why: &str) -> CodeWant {
    use kael_catalog::domain::model_table::TaskType;
    let local = crate::domain::local_judge::judge(request);
    if security == Security::Weak && local.edit_p >= CODE_EDIT_P {
        return CodeWant {
            tier: 2,
            confident: true,
            security: true,
            reason: format!("jev unavailable ({why}); local: changes auth/session code"),
            signals: Value::Null.into(),
        };
    }
    let (tier, confident) = match local.task {
        TaskType::Security | TaskType::HardDebug | TaskType::Review => (2, local.task_confidence >= 0.5),
        TaskType::Explain | TaskType::SimpleEdit | TaskType::CurrentInfo => {
            let tier = if local.task_confidence >= cheap_threshold { 0 } else { 1 };
            (tier, local.task_confidence >= 0.5)
        }
        TaskType::Feature | TaskType::Docs | TaskType::Frontend => (1, local.task_confidence >= 0.5),
        TaskType::Unclear => (fallback, false),
    };
    CodeWant {
        tier,
        confident,
        security: local.task == TaskType::Security,
        reason: format!("jev unavailable ({why}); local: {} ({:.2})", local.task, local.task_confidence),
        signals: Value::Null.into(),
    }
}

/// The tier from the batch's answers: security review, confident reasoning (at or above
/// `strong_threshold`) and edits to auth code go strong; everything else is everyday work.
pub(super) fn tier_want(answers: &Value, security: Security, strong_threshold: f64) -> anyhow::Result<CodeWant> {
    let ans = decode_choice(answers, Q_TIER)?;
    let edit_p = decode_noul(answers, Q_EDIT)?;
    let sec_p = decode_noul(answers, Q_SECURITY)?;
    let tag = format!("{} {:.2}, edit p {:.2}, sec p {:.2}", ans.choice, ans.confidence, edit_p, sec_p);
    let signals = json!({
        "choice": ans.choice, "confidence": ans.confidence, "edit_p": edit_p, "sec_p": sec_p,
        "security": format!("{security:?}").to_lowercase(),
    }).into();
    if sec_p >= CODE_SECURITY_P {
        return Ok(CodeWant { tier: 2, confident: true, security: true, reason: format!("security review ({tag})"), signals });
    }
    let changes_auth = security == Security::Weak && edit_p >= CODE_EDIT_P;
    if ans.choice == "reasoning" && ans.confidence >= strong_threshold {
        let also = if changes_auth { ", changes auth/session code" } else { "" };
        return Ok(CodeWant { tier: 2, confident: true, security: changes_auth, reason: format!("confidently reasoning{also} ({tag})"), signals });
    }
    if changes_auth {
        return Ok(CodeWant { tier: 2, confident: true, security: true, reason: format!("changes auth/session code ({tag})"), signals });
    }
    let confident = (matches!(ans.choice.as_str(), "simple" | "standard") && ans.confidence >= 0.5)
        || (ans.choice == "unclear" && edit_p < 0.2);
    Ok(CodeWant { tier: 1, confident, security: false, reason: format!("everyday ({tag})"), signals })
}

/// `want` (headed to the strong model) with `very_hard`'s answer: logged as `hard_p`, and
/// tier 3 at or above `cutoff`.
fn with_hard_p(mut want: CodeWant, hard_p: f64, cutoff: f64) -> CodeWant {
    let mut signals = want.signals.to_json();
    match &mut signals {
        Value::Object(o) => {
            o.insert("hard_p".into(), json!(hard_p));
        }
        s => *s = json!({ "hard_p": hard_p }),
    }
    want.signals = signals.into();
    if hard_p >= cutoff {
        want.tier = 3;
        want.reason = format!("very hard (hard p {hard_p:.2}): {}", want.reason);
    }
    want
}
