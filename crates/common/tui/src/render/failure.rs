//! Failures in words: the inline failover note, the fatal error block, and the message
//! for a turn nothing could take. The wording of each failure kind lives in one place.

use kael_backend::{ErrorKind, ProviderId};
use kael_providers::domain::readiness::NO_GO_PLAN_STEP;

use crate::render::look::{rule, Look, GUTTER};
use crate::render::provider_view::{AvailRow, ProviderStatus};
use crate::render::style::Style;
use crate::render::text::{capitalised, one_line};
use crate::render::width::{clamp_width, display_width, truncate_to_width};

/// What one failure kind says, in each place it is shown. One function per kind below
/// fills it in, so the wording of a kind lives in one place.
struct KindText {
    /// The inline sentence for [`failover_note`].
    inline: String,
    /// What to do next, in one clause, shown after the sentence.
    hint: Option<String>,
    /// The heading of an [`error_block`].
    block_title: &'static str,
    /// The "Try:" list.
    steps: Vec<String>,
}

/// A reset time worth printing: the CLI's own wording, not an epoch number.
fn reset_label(resets_at: Option<&str>) -> Option<String> {
    let r = one_line(resets_at?);
    (!r.is_empty() && !r.chars().all(|c| c.is_ascii_digit())).then_some(r)
}

/// How to log in to `provider`, from the one table in [`kael_doctor::domain::diagnose::provider_checks`].
fn login_hint(provider: &str) -> String {
    match provider.parse::<ProviderId>() {
        Ok(p) => kael_providers::domain::login_hints::login_instruction(p),
        Err(_) => format!("log in to {provider}"),
    }
}

/// [`login_hint`] after a login or a key was refused.
fn login_again_hint(provider: &str) -> String {
    provider.parse::<ProviderId>().map_or_else(|_| login_hint(provider), kael_providers::domain::login_hints::login_again)
}

fn unusable_here_hint(provider: &str) -> String {
    match provider {
        GO => format!("it {}", kael_providers::domain::login_hints::unusable_here_hint(ProviderId::OpenCodeGo)),
        "codex" => "it only works in folders tracked by git (optional: run `git init` here to allow it)".into(),
        "antigravity" | "gemini" => "it needs a trusted folder (run `agy` here once and trust it)".into(),
        _ => "it refuses to run in this directory".into(),
    }
}

fn unsupported_hint(provider: &str) -> String {
    match provider {
        "antigravity" | "gemini" => "Google retired this Gemini CLI login; install Antigravity (`agy`) and log in there".into(),
        _ => "its service no longer accepts this CLI; update or replace it".into(),
    }
}

/// When a provider comes back: `back at 5pm` for a time, `back Nov 24` for a day.
fn back_at(when: &str) -> String {
    if when.starts_with(|c: char| c.is_ascii_digit()) {
        format!("back at {when}")
    } else {
        format!("back {when}")
    }
}

fn quota_text(resets_at: Option<&str>, provider: &str) -> KindText {
    let when = reset_label(resets_at);
    let inline = match &when {
        Some(w) => format!("{provider} hit its limit · {}", back_at(w)),
        None => format!("{provider} hit its limit"),
    };
    let wait = match &when {
        Some(w) => format!("Wait for the limit to reset ({w}) and send the turn again"),
        None => "Wait for the limit to reset, then send the turn again".into(),
    };
    KindText {
        inline,
        hint: None,
        block_title: "Usage limit reached",
        steps: vec![wait, "Use another provider now: `/model auto` or `/model <provider>`".into(), "See what is ready: `/providers`".into()],
    }
}

fn entitlement_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} is not on your plan"),
        hint: None,
        block_title: "Model not on your plan",
        steps: vec![
            "Let the router pick a model your plan includes: `/model auto`".into(),
            format!("Check what {provider} offers you: `/providers`"),
        ],
    }
}

fn auth_text(provider: &str) -> KindText {
    let hint = login_again_hint(provider);
    let need = if matches!(provider, "deepseek" | "opencode-go") { "needs a valid API key" } else { "needs a login" };
    KindText {
        inline: format!("{provider} {need}"),
        steps: vec![capitalised(&hint), "Then check it with `/providers refresh`".into()],
        hint: Some(hint),
        block_title: "Login needed",
    }
}

fn plan_excluded_text(provider: &str) -> KindText {
    KindText {
        inline: format!("{provider} is not part of your plan"),
        hint: None,
        block_title: "Not part of your plan",
        steps: vec![
            format!("Upgrade the {provider} plan, or log in with an account whose plan includes it, then `/providers refresh`"),
            "Use another provider now: `/model auto` or `/model <provider>`".into(),
        ],
    }
}

const GO: &str = "opencode-go";

fn no_go_plan_text() -> KindText {
    KindText {
        inline: "this OpenCode key has no Go plan".into(),
        hint: None,
        block_title: "No Go plan",
        steps: vec![format!("{NO_GO_PLAN_STEP}, then `/providers refresh`"), "Use another provider now: `/model auto`".into()],
    }
}

/// Too many requests at once ends as a connection failure too, since both pass by themselves.
fn go_busy_text(model: &str) -> KindText {
    KindText {
        inline: format!("{GO}:{model} is busy or can't be reached"),
        hint: None,
        block_title: "Busy or out of reach",
        steps: vec!["Send it again in a moment, and check your connection if it stays".into(), "See what can run now: `/providers`".into()],
    }
}

fn out_of_credit_text(provider: &str) -> KindText {
    KindText {
        inline: format!("{provider} has no credit left"),
        hint: None,
        block_title: "No credit left",
        steps: vec![
            format!("Top up the {provider} account, then check it with `/providers refresh`"),
            "Use another provider now: `/model auto` or `/model <provider>`".into(),
        ],
    }
}

fn empty_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} gave an empty answer"),
        hint: None,
        block_title: "Empty answer",
        steps: vec!["Send it again".into(), "Or pick another model: `/model <provider>`".into()],
    }
}

fn stalled_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} stopped answering"),
        hint: None,
        block_title: "Stopped answering",
        steps: vec![
            "Send it again, or split the task into smaller steps".into(),
            "If the work is just slow, allow more time (advanced: raise `CODE_IDLE_TIMEOUT_SECS`)".into(),
        ],
    }
}

fn unusable_here_text(provider: &str) -> KindText {
    let hint = unusable_here_hint(provider);
    KindText {
        inline: format!("{provider} can't run in this directory"),
        steps: vec![capitalised(&hint), "Or use another provider: `/model auto`".into()],
        hint: Some(hint),
        block_title: "Can't run in this directory",
    }
}

fn unsupported_text(provider: &str) -> KindText {
    let hint = unsupported_hint(provider);
    KindText {
        inline: format!("{provider} is no longer supported by its service"),
        steps: vec![capitalised(&hint), "Or use another provider: `/model auto`".into()],
        hint: Some(hint),
        block_title: "This CLI is no longer supported",
    }
}

fn network_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} couldn't connect"),
        hint: None,
        block_title: "Connection problem",
        steps: vec!["Check your connection, then send it again".into(), "See what can run now: `/providers`".into()],
    }
}

fn denied_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} refused access"),
        hint: None,
        block_title: "Access denied",
        steps: vec![
            format!("Check that your {provider} account or organisation allows this model"),
            "Or use another provider: `/model auto`".into(),
        ],
    }
}

fn tool_denied_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} stopped after a tool was denied"),
        hint: None,
        block_title: "A tool was denied",
        steps: vec![
            "Run it in a regular Kael session, where Kael asks you before a tool runs".into(),
            "Or allow the tool ahead of time (advanced: `CODE_ALLOWED_TOOLS`, e.g. \"Bash(python3 *)\")".into(),
        ],
    }
}

fn folder_gone_text() -> KindText {
    KindText {
        inline: "the working folder was moved or deleted".into(),
        hint: None,
        block_title: "The working folder is gone",
        steps: vec!["Put the folder back, or start Kael again in a folder that exists".into()],
    }
}

fn blocked_text(provider: &str, by: kael_backend::BlockedBy) -> KindText {
    KindText {
        inline: format!("{provider} couldn't do it ({})", by.label()),
        hint: None,
        block_title: "The model said it couldn't do this",
        steps: vec!["Send it again, or pick another model: `/model`".into(), "See what can run now: `/providers`".into()],
    }
}

fn other_text(provider: &str, model: &str) -> KindText {
    KindText {
        inline: format!("{provider}:{model} failed"),
        hint: None,
        block_title: "The turn failed",
        steps: vec!["Send it again".into(), "If it keeps failing, check the setup: `kael doctor`".into()],
    }
}

fn kind_text(kind: &ErrorKind, provider: &str, model: &str) -> KindText {
    match kind {
        ErrorKind::Quota { resets_at } => quota_text(resets_at.as_deref(), provider),
        ErrorKind::ModelQuota { resets_at } => quota_text(resets_at.as_deref(), &format!("{provider}:{model}")),
        ErrorKind::NotEntitled => entitlement_text(provider, model),
        ErrorKind::Auth => auth_text(provider),
        ErrorKind::OutOfCredit => out_of_credit_text(provider),
        ErrorKind::PlanExcluded if provider == GO => no_go_plan_text(),
        ErrorKind::PlanExcluded => plan_excluded_text(provider),
        ErrorKind::Empty => empty_text(provider, model),
        ErrorKind::Stalled => stalled_text(provider, model),
        ErrorKind::UnusableHere => unusable_here_text(provider),
        ErrorKind::Unsupported => unsupported_text(provider),
        ErrorKind::Network if provider == GO => go_busy_text(model),
        ErrorKind::Network => network_text(provider, model),
        ErrorKind::Denied => denied_text(provider, model),
        ErrorKind::ToolDenied => tool_denied_text(provider, model),
        ErrorKind::FolderGone => folder_gone_text(),
        ErrorKind::Blocked(by) => blocked_text(provider, *by),
        ErrorKind::Other => other_text(provider, model),
    }
}

/// The "Try:" steps that fit `kind` for `provider`, for [`error_block`].
pub fn next_steps_for(kind: &ErrorKind, provider: &str) -> Vec<String> {
    kind_text(kind, provider, "").steps
}

/// The mark for a failure kind (never colour alone): `■` a limit, `◌` a login, `✗` the rest.
fn kind_mark(kind: &ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Quota { .. } | ErrorKind::ModelQuota { .. } => "■",
        ErrorKind::Auth => "◌",
        _ => "✗",
    }
}

/// A failure kind's mark and words in their colour: amber for a login (the person acts),
/// rust for the rest (stopped or failed).
fn kind_paint(kind: &ErrorKind, s: &str, lk: &Look) -> String {
    if matches!(kind, ErrorKind::Auth) {
        lk.decide(s)
    } else {
        lk.alert(s)
    }
}

/// `text` with each `` `backtick span` `` in ink, the rest painted by `rest`. Unchanged spans
/// when the backticks do not pair up (so a stray one never swallows the rest of a message).
fn with_code(text: &str, lk: &Look, rest: impl Fn(&str) -> String) -> String {
    if !text.matches('`').count().is_multiple_of(2) {
        return rest(text);
    }
    text.split('`')
        .enumerate()
        .map(|(i, part)| if i % 2 == 1 { lk.ink(&format!("`{part}`")) } else { rest(part) })
        .collect()
}

/// The note for a model that failed while the turn moves on, in one line:
/// `■ claude hit its limit · back at 5pm → trying codex · gpt-6.1-sol`, or, with nothing to
/// move to (`to` is `None`), just the problem and what to do:
/// `◌ codex needs a login: run `codex login``. `discarded` adds
/// `(partial output discarded)` for an attempt that had already shown output. The screen
/// shows it as a [`failover_block`].
pub fn failover_note(
    from_provider: &str,
    model: &str,
    kind: &ErrorKind,
    to: Option<(&str, &str)>,
    discarded: bool,
    style: Style,
) -> String {
    let lk = Look::new(style);
    let k = kind_text(kind, from_provider, model);
    let mut s = format!("{} {}", kind_paint(kind, kind_mark(kind), &lk), k.inline);
    if let Some(h) = &k.hint {
        s.push_str(": ");
        s.push_str(&with_code(h, &lk, str::to_string));
    }
    if let Some((p, m)) = to {
        s.push_str(&format!(" → trying {p} · {m}"));
    }
    if discarded {
        s.push(' ');
        s.push_str(&lk.faint("(partial output discarded)"));
    }
    s
}

/// A model that failed while the turn moves on, as a block under the empty speaker gutter:
/// the problem set into a rule, both in rust (amber for a login),
/// `       ■ claude hit its limit · back at 5pm ─────────────`, and under it in
/// secondary what to do and where the turn goes on:
/// `         continuing on codex gpt-6.1-sol with everything claude read`. Nothing is
/// filled.
pub fn failover_block(
    from_provider: &str,
    model: &str,
    kind: &ErrorKind,
    to: Option<(&str, &str)>,
    discarded: bool,
    style: Style,
    width: usize,
) -> String {
    failover_block_in(from_provider, model, kind, to, discarded, &Look::new(style), width)
}

pub(crate) fn failover_block_in(
    from_provider: &str,
    model: &str,
    kind: &ErrorKind,
    to: Option<(&str, &str)>,
    discarded: bool,
    lk: &Look,
    width: usize,
) -> String {
    let width = clamp_width(width);
    let k = kind_text(kind, from_provider, model);
    let head = format!("{} {}", kind_mark(kind), k.inline);
    let fill = width.saturating_sub(GUTTER + display_width(&head) + 1);
    let top = format!("{}{} {}", " ".repeat(GUTTER), kind_paint(kind, &head, lk), kind_paint(kind, &rule(fill), lk));
    let mut rows = vec![truncate_to_width(top.trim_end(), width)];
    let said = |full: bool| {
        let mut said: Vec<String> = Vec::new();
        if let Some(h) = &k.hint {
            said.push(with_code(h, lk, |t| lk.secondary(t)));
        }
        if let Some((p, m)) = to {
            let on = format!("continuing on {p} {m}").trim_end().to_string();
            said.push(lk.secondary(&if full { format!("{on} with everything {from_provider} read") } else { on }));
        }
        if discarded {
            said.push(lk.faint("partial output discarded"));
        }
        format!("{}{}", " ".repeat(GUTTER + 2), said.join(&lk.secondary(" · ")))
    };
    let next = Some(said(true)).filter(|r| display_width(r) <= width).unwrap_or_else(|| said(false));
    if display_width(&next) > GUTTER + 2 {
        rows.push(truncate_to_width(&next, width));
    }
    rows.join("\n")
}

const MAX_DETAIL_LINES: usize = 3;
const MAX_DETAIL_COLS: usize = 160;

/// Up to three trimmed, plain lines of a CLI message.
fn detail_lines(message: &str) -> Vec<String> {
    let msg = message.trim();
    let msg = msg.strip_prefix("[error]").map_or(msg, str::trim_start);
    let all: Vec<String> = msg.split('\n').map(one_line).filter(|l| !l.is_empty()).collect();
    let more = all.len() > MAX_DETAIL_LINES;
    let mut lines: Vec<String> = all.into_iter().take(MAX_DETAIL_LINES).map(|l| truncate_to_width(&l, MAX_DETAIL_COLS)).collect();
    if more {
        if let Some(last) = lines.last_mut() {
            last.push_str(" …");
        }
    }
    lines
}

/// A title, detail lines and a "Try:" list: the shape of every fatal message. The title and
/// its `✗` in rust, the detail in secondary, the steps in secondary with code in ink.
pub(super) fn block(title: &str, details: &[String], steps: &[String], style: Style) -> String {
    let lk = Look::new(style);
    let mut lines = vec![lk.alert(&format!("✗ {}", one_line(title)))];
    lines.extend(details.iter().map(|d| format!("  {}", lk.secondary(&one_line(d)))));
    if !steps.is_empty() {
        lines.push(format!("  {}", lk.faint("Try:")));
        lines.extend(steps.iter().map(|s| format!("    {} {}", lk.faint("•"), with_code(&one_line(s), &lk, |t| lk.secondary(t)))));
    }
    lines.join("\n")
}

/// A fatal turn error: a rust title for the kind, the CLI's message in secondary (at most 3
/// lines, trimmed, control characters removed) and the steps to try (see
/// [`next_steps_for`]).
pub fn error_block(kind: &ErrorKind, message: &str, next_steps: &[String], style: Style) -> String {
    let title = kind_text(kind, "", "").block_title;
    block(title, &detail_lines(message), next_steps, style)
}

/// A message in the shape of every fatal message: a rust title, detail lines and
/// a "Try:" list of steps. For callers that have their own wording.
pub fn problem_block(title: &str, details: &[String], steps: &[String], style: Style) -> String {
    block(title, details, steps, style)
}

/// Why nothing could run, plainly, and the fix: the models this turn tried and why each failed
/// (`tried`, empty when nothing was tried), which providers are ready, why each other one is
/// not, and the commands that help (`/providers`, `kael doctor`). OpenCode Go without a key is
/// left out: it is a plan to buy, not a gap in the setup.
pub fn no_route_message(task: &str, tried: &[String], rows: &[AvailRow], style: Style) -> String {
    no_route_message_for(task, tried, "", rows, style, true)
}

/// [`no_route_message`] tailored for interactive sessions (`interactive = true`, showing
/// `/providers` slash-command hints) or one-shot `-p` runs (`interactive = false`, omitting
/// slash commands and pointing to `kael doctor`). `why` says what rule keeps a provider out of it.
pub fn no_route_message_for(task: &str, tried: &[String], why: &str, rows: &[AvailRow], style: Style, interactive: bool) -> String {
    let task_trimmed = task.trim();
    let title = match (tried.is_empty(), task_trimmed.is_empty() || task_trimmed.eq_ignore_ascii_case("unclear")) {
        (false, _) => "No model could finish this turn".to_string(),
        (true, true) => "Nothing can take this turn".to_string(),
        (true, false) => format!("Nothing can take this {} turn", one_line(task_trimmed)),
    };
    let ready: Vec<&str> = rows.iter().filter(|r| r.usable()).map(|r| r.provider.as_str()).collect();
    let mut details: Vec<String> = tried.iter().map(|t| format!("Tried {t}")).collect();
    details.push(if ready.is_empty() {
        "No provider is ready to run it.".to_string()
    } else {
        format!("Ready now, but none could take it: {}", ready.join(", "))
    });
    let mut steps = if interactive {
        vec!["See why each one can't run: `/providers`".to_string()]
    } else {
        Vec::new()
    };
    let mut fixable = false;
    for r in rows {
        let name = &r.provider;
        if r.off {
            details.push(format!("{name}: you turned it off"));
            if interactive {
                steps.push(format!("Turn {name} back on: `/providers {name} on`"));
            }
            continue;
        }
        match (&r.cooldown, r.status) {
            (Some(left), _) => {
                details.push(format!("{name}: cooling down after a usage limit ({left} left)"));
                let or = if name == GO { "try it again with `/providers refresh` in `kael`" } else { "use another provider" };
                steps.push(format!("Wait for {name}'s limit to reset, or {or}"));
            }
            (None, ProviderStatus::Ready) => {}
            (None, ProviderStatus::NoKey) if name == GO => {}
            (None, ProviderStatus::NotLoggedIn) if name == GO => {
                details.push(format!("{name}: OpenCode refused its key"));
                steps.push(capitalised(&login_again_hint(name)));
                fixable = true;
            }
            (None, ProviderStatus::NoPlan) if name == GO => {
                details.push(format!("{name}: this OpenCode key has no Go plan"));
                steps.push(NO_GO_PLAN_STEP.to_string());
                fixable = true;
            }
            (None, ProviderStatus::NotInstalled | ProviderStatus::Unknown) if name == GO => details.push(format!("{name}: {}", one_line(&r.detail))),
            (None, ProviderStatus::NotLoggedIn) => {
                details.push(format!("{name}: not logged in"));
                steps.push(capitalised(&login_hint(name)));
                fixable = true;
            }
            (None, ProviderStatus::NoKey) => {
                details.push(format!("{name}: no API key"));
                steps.push(capitalised(&login_hint(name)));
                fixable = true;
            }
            (None, ProviderStatus::NotInstalled) => details.push(format!("{name}: not installed")),
            (None, ProviderStatus::Unknown) => details.push(format!("{name}: could not be checked")),
            (None, ProviderStatus::NoPlan) => {
                details.push(format!("{name}: its plan cannot use it"));
                steps.push(format!("Upgrade the {name} plan, or log in with an account whose plan includes it"));
                fixable = true;
            }
        }
    }
    if !why.is_empty() {
        details.push(why.to_string());
    }
    if fixable && interactive {
        steps.push("Then run `/providers refresh` and send it again".to_string());
    }
    steps.push("Check the whole setup: `kael doctor`".to_string());
    block(&title, &details, &steps, style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, display_width};
    use crate::render::test_facts::*;
    use kael_doctor::domain::diagnose::provider_checks::login_steps;
    use kael_providers::domain::login_hints::{install_hint, login_command, login_instruction};
    use kael_shared::ALL_PROVIDERS;

    #[test]
    fn doctor_steps_and_messages_use_the_same_login_command() {
        for p in ALL_PROVIDERS {
            let steps = login_steps(p, "~/.kael.env").join("\n");
            let sentence = login_instruction(p);
            match login_command(p) {
                Some(cmd) => {
                    assert!(steps.contains(cmd), "{p}: {steps}");
                    assert!(sentence.contains(&format!("`{cmd}`")), "{p}: {sentence}");
                    assert_eq!(crate::render::next_steps_for(&kael_backend::ErrorKind::Auth, p.as_str())[0].to_lowercase(), sentence.to_lowercase());
                }
                None => {
                    let key = kael_providers::domain::login_hints::host_key(p).unwrap_or(if p == ProviderId::OpenCodeGo { "OPENCODE_API_KEY" } else { "DEEPSEEK_API_KEY" });
                    assert!(steps.contains(key) && sentence.contains(key), "{p}: {steps} / {sentence}");
                }
            }
            assert!(!install_hint(p).is_empty());
        }
    }

    /// (kind, from provider, model, where to, partial output discarded, expected note)
    type Case<'a> = (ErrorKind, &'a str, &'a str, Option<(&'a str, &'a str)>, bool, &'a str);

    #[test]
    fn failover_notes_per_kind() {
        let to = Some(("codex", "gpt-6.1-sol"));
        let cases: Vec<Case> = vec![
            (quota(), "claude", "opus", to, false, "■ claude hit its limit · back at 5pm → trying codex · gpt-6.1-sol"),
            (ErrorKind::Quota { resets_at: None }, "claude", "opus", to, false, "■ claude hit its limit → trying codex · gpt-6.1-sol"),
            (ErrorKind::Quota { resets_at: Some("1794853451".into()) }, "claude", "opus", None, false, "■ claude hit its limit"),
            (ErrorKind::NotEntitled, "claude", "opus", to, false, "✗ claude:opus is not on your plan → trying codex · gpt-6.1-sol"),
            (ErrorKind::Auth, "codex", "gpt", None, false, "◌ codex needs a login: run `codex login`"),
            (ErrorKind::Auth, "claude", "x", Some(("codex", "g")), false, "◌ claude needs a login: run `claude auth login` → trying codex · g"),
            (ErrorKind::Auth, "deepseek", "x", None, false, "◌ deepseek needs a valid API key: add `DEEPSEEK_API_KEY` to ~/.kael.env"),
            (ErrorKind::Auth, "opencode-go", "x", None, false, "◌ opencode-go needs a valid API key: correct `OPENCODE_API_KEY` in ~/.kael.env; if your shell sets it, correct it there and start Kael again"),
            (ErrorKind::Empty, "codex", "gpt", to, false, "✗ codex:gpt gave an empty answer → trying codex · gpt-6.1-sol"),
            (ErrorKind::Stalled, "codex", "gpt", to, false, "✗ codex:gpt stopped answering → trying codex · gpt-6.1-sol"),
            (ErrorKind::UnusableHere, "codex", "gpt", Some(("claude", "sonnet")), false, "✗ codex can't run in this directory: it only works in folders tracked by git (optional: run `git init` here to allow it) → trying claude · sonnet"),
            (ErrorKind::UnusableHere, "gemini", "x", None, false, "✗ gemini can't run in this directory: it needs a trusted folder (run `agy` here once and trust it)"),
            (ErrorKind::Other, "grok", "g5", Some(("claude", "sonnet")), false, "✗ grok:g5 failed → trying claude · sonnet"),
            (quota(), "claude", "opus", to, true, "■ claude hit its limit · back at 5pm → trying codex · gpt-6.1-sol (partial output discarded)"),
        ];
        for (kind, from, model, to, discarded, want) in cases {
            assert_eq!(failover_note(from, model, &kind, to, discarded, OFF), want, "{kind:?}");
        }
    }

    #[test]
    fn failover_note_styles_are_additive() {
        for kind in all_kinds() {
            for discarded in [false, true] {
                let styled = failover_note("claude", "opus", &kind, Some(("codex", "g")), discarded, ON);
                let plain = failover_note("claude", "opus", &kind, Some(("codex", "g")), discarded, OFF);
                assert_eq!(strip_ansi(&styled), plain);
                no_esc(&plain);
            }
        }
        let s = failover_note("codex", "g", &ErrorKind::Auth, None, false, ON);
        assert!(!s.contains("\x1b[36m"), "code is not cyan: {s:?}");
        assert!(s.starts_with("\x1b[") && strip_ansi(&s).starts_with("◌ codex"), "{s:?}");
    }

    #[test]
    fn a_failover_block_is_the_problem_set_into_a_rust_rule_and_what_next_under_it() {
        let to = Some(("codex", "gpt-6.1-sol"));
        let s = failover_block("claude", "opus", &quota(), to, false, OFF, 80);
        let rows = lines(&s);
        assert_eq!(rows[0], format!("       ■ claude hit its limit · back at 5pm {}", "─".repeat(80 - 44)));
        assert_eq!(rows[1], "         continuing on codex gpt-6.1-sol with everything claude read");
        assert_eq!(rows.len(), 2);
        assert_eq!(display_width(rows[0]), 80);
        assert_eq!(lines(&failover_block("claude", "opus", &quota(), to, false, OFF, 60))[1], "         continuing on codex gpt-6.1-sol", "the rest is left off when it does not fit");
        let s = failover_block("codex", "gpt", &ErrorKind::Auth, None, true, OFF, 80);
        assert_eq!(lines(&s)[1], "         run `codex login` · partial output discarded");
        assert!(lines(&s)[0].starts_with("       ◌ codex needs a login ─"));
        assert_eq!(failover_block("grok", "g5", &ErrorKind::Other, None, false, OFF, 40), format!("       ✗ grok:g5 failed {}", "─".repeat(40 - 24)), "nothing to say under it: one row");
        let lk = Look::with(ON, crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let on = failover_block_in("claude", "opus", &quota(), to, false, &lk, 60);
        let rows = lines(&on);
        assert!(rows[0].contains("\x1b[38;2;239;125;97m■ claude") && rows[0].contains("\x1b[38;2;239;125;97m─"), "rust line and rust rule: {:?}", rows[0]);
        assert!(!rows[0].contains("48;"), "nothing is filled: {:?}", rows[0]);
        assert!(rows[1].contains("38;2;179;172;160"), "what next is secondary: {:?}", rows[1]);
        assert_eq!(strip_ansi(&on), failover_block("claude", "opus", &quota(), to, false, OFF, 60));
        for kind in all_kinds() {
            no_esc(&failover_block("claude", "opus", &kind, to, true, OFF, 30));
            for row in lines(&failover_block("claude", "opus", &kind, to, true, ON, 30)) {
                assert!(display_width(&strip_ansi(row)) <= 30, "{row:?}");
            }
        }
    }

    #[test]
    fn error_blocks() {
        let steps = next_steps_for(&ErrorKind::Auth, "codex");
        let s = error_block(&ErrorKind::Auth, "[error] codex gpt failed: 401 Unauthorized\n\n  token expired  \nthird\nfourth", &steps, OFF);
        assert_eq!(
            s,
            "✗ Login needed\n  codex gpt failed: 401 Unauthorized\n  token expired\n  third …\n  Try:\n    • Run `codex login`\n    • Then check it with `/providers refresh`"
        );
        assert_eq!(error_block(&ErrorKind::Other, "boom", &[], OFF), "✗ The turn failed\n  boom");
        assert_eq!(error_block(&ErrorKind::Empty, "  \n ", &[], OFF), "✗ Empty answer");
    }

    #[test]
    fn error_block_is_safe_with_hostile_messages() {
        let msg = "\x1b[2J\x1b]0;pwned\x07bad\r\nline\x08two";
        for style in [ON, OFF] {
            let s = error_block(&ErrorKind::Other, msg, &[], style);
            let body: Vec<&str> = s.split('\n').skip(1).collect();
            for l in body {
                assert!(!strip_ansi(l).contains(|c: char| c.is_control()), "{l:?}");
            }
        }
        no_esc(&error_block(&ErrorKind::Other, msg, &[], OFF));
        let long = "x".repeat(500);
        let s = error_block(&ErrorKind::Other, &long, &[], OFF);
        assert!(display_width(s.split('\n').nth(1).unwrap()) <= MAX_DETAIL_COLS + 2);
    }

    #[test]
    fn every_kind_has_steps_and_a_title() {
        for kind in all_kinds() {
            let steps = next_steps_for(&kind, "codex");
            assert!(!steps.is_empty(), "{kind:?}");
            let s = error_block(&kind, "msg", &steps, OFF);
            no_esc(&s);
            assert!(s.starts_with("✗ "));
            assert!(s.contains("Try:"));
        }
    }

    #[test]
    fn opencode_go_failures_have_their_own_words() {
        assert!(kind_text(&ErrorKind::PlanExcluded, GO, "m").inline.contains("no Go plan"));
        assert!(kind_text(&ErrorKind::Network, GO, "m").inline.contains("busy"));
        let old = kind_text(&ErrorKind::UnusableHere, GO, "m");
        assert!(old.hint.as_deref().is_some_and(|h| h.contains("claude update") && h.contains("/providers refresh")), "{:?}", old.hint);
    }

    #[test]
    fn with_nothing_to_run_opencode_go_is_named_only_to_who_has_a_key() {
        let text = |status, detail: &str| no_route_message("feature", &[], &[AvailRow { detail: detail.into(), ..AvailRow::new(GO, status) }], OFF);
        assert!(!text(ProviderStatus::NoKey, "set OPENCODE_API_KEY").to_lowercase().contains("opencode"));
        assert!(text(ProviderStatus::NotInstalled, "needs `claude` 2.1.260 or newer").contains("opencode-go: needs `claude` 2.1.260 or newer"));
        assert!(text(ProviderStatus::NoPlan, "this OpenCode key has no Go plan").contains("opencode-go: this OpenCode key has no Go plan"));
        assert!(text(ProviderStatus::NoPlan, "").contains("Use a key from the OpenCode workspace that has the Go plan"));
        let refused = text(ProviderStatus::NotLoggedIn, "");
        assert!(refused.contains("opencode-go: OpenCode refused its key") && refused.contains("Correct `OPENCODE_API_KEY`"), "{refused}");
    }

    #[test]
    fn no_route_explains_and_fixes() {
        let s = no_route_message("feature", &[], &rows(), OFF);
        assert_eq!(
            s,
            "✗ Nothing can take this feature turn\n  No provider is ready to run it.\n  claude: cooling down after a usage limit (2h 10m left)\n  codex: not logged in\n  gemini: not installed\n  deepseek: no API key\n  grok: could not be checked\n  Try:\n    • See why each one can't run: `/providers`\n    • Wait for claude's limit to reset, or use another provider\n    • Run `codex login`\n    • Add `DEEPSEEK_API_KEY` to ~/.kael.env\n    • Then run `/providers refresh` and send it again\n    • Check the whole setup: `kael doctor`"
        );
        let sec = no_route_message_for("security", &[], "Security work never goes to grok: \"escape\" in your message reads as security work.", &rows(), OFF, true);
        assert!(sec.contains("\n  Security work never goes to grok: \"escape\" in your message reads as security work.\n"), "{sec}");
        let none = no_route_message("", &[], &[], OFF);
        assert!(none.starts_with("✗ Nothing can take this turn\n  No provider is ready"));
        assert!(none.contains("/providers") && none.contains("kael doctor"));
        let ready = vec![AvailRow::new("codex", ProviderStatus::Ready)];
        assert!(no_route_message("docs", &[], &ready, OFF).contains("Ready now, but none could take it: codex"));
        let tried = ["claude claude-opus-5-5 (network)".to_string(), "codex gpt-6.1-sol (limit)".to_string()];
        let after = no_route_message("feature", &tried, &ready, OFF);
        assert!(
            after.starts_with("✗ No model could finish this turn\n  Tried claude claude-opus-5-5 (network)\n  Tried codex gpt-6.1-sol (limit)\n  Ready now, but none could take it: codex"),
            "{after}"
        );
        assert!(after.contains("`/providers`"), "{after}");
        let unclear = no_route_message("unclear", &[], &[], OFF);
        assert!(unclear.starts_with("✗ Nothing can take this turn\n"), "{unclear}");
        assert!(!unclear.contains("unclear"), "{unclear}");
        let headless = no_route_message_for("unclear", &[], "", &rows(), OFF, false);
        assert!(!headless.contains("/providers"), "headless -p must omit slash commands: {headless}");
        assert!(headless.contains("kael doctor"), "{headless}");
    }

    #[test]
    fn new_failure_kinds_have_their_own_words() {
        use ErrorKind::{Denied, Network, ToolDenied};
        assert_eq!(failover_note("codex", "gpt", &Network, Some(("claude", "sonnet")), false, OFF), "✗ codex:gpt couldn't connect → trying claude · sonnet");
        assert_eq!(failover_note("grok", "g5", &Denied, None, false, OFF), "✗ grok:g5 refused access");
        assert!(error_block(&Network, "connection refused", &next_steps_for(&Network, "codex"), OFF).starts_with("✗ Connection problem\n  connection refused\n  Try:\n    • Check your connection"));
        assert!(error_block(&Denied, "HTTP 403", &next_steps_for(&Denied, "codex"), OFF).contains("Check that your codex account or organisation allows this model"));
        assert!(error_block(&ToolDenied, "stopped", &next_steps_for(&ToolDenied, "claude"), OFF).starts_with("✗ A tool was denied"));
    }

    #[test]
    fn a_problem_block_has_a_title_details_and_steps() {
        let s = problem_block("Title", &["why".to_string()], &["Do `x`".to_string()], OFF);
        assert_eq!(s, "✗ Title\n  why\n  Try:\n    • Do `x`");
    }
}
