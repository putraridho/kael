//! Providers as the user sees them: the shared row type, the startup glyph line and
//! the `/providers` table.

use kael_providers::domain::availability::opencode_go::{KEY_REFUSED, NOT_READY};

use crate::render::look::{marker, menu_top, Look, Role};
use crate::render::style::Style;
use crate::render::text::one_line;
use crate::render::width::{clamp_width, display_width, pad_to_width, truncate_to_width};

/// Whether a provider can be used, mirroring the availability probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderStatus {
    Ready,
    NotInstalled,
    NotLoggedIn,
    NoKey,
    /// Logged in, but the plan cannot use this CLI and gives no free use of it.
    NoPlan,
    Unknown,
}

impl ProviderStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotInstalled => "not installed",
            Self::NotLoggedIn => "not logged in",
            Self::NoKey => "no key",
            Self::NoPlan => "no plan",
            Self::Unknown => "unknown",
        }
    }
}

/// One provider as `/providers` and the no-route message show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailRow {
    pub provider: String,
    pub status: ProviderStatus,
    pub plan: Option<String>,
    /// Models the login lists; `None` means every model the router knows.
    pub models: Option<Vec<String>>,
    /// Why, in a few words, from the probe.
    pub detail: String,
    pub verified: bool,
    /// How long a usage-limit cooldown has left, e.g. `2h 10m`.
    pub cooldown: Option<String>,
    /// The CLI that runs it when the ID does not say (`gemini` runs `agy` without Gemini CLI).
    pub via: Option<String>,
    /// The person turned it off (`/providers <name> off`): routing leaves it out.
    pub off: bool,
}

impl AvailRow {
    /// The status in words. OpenCode Go is no program of its own, so it is never "not installed".
    fn label(&self) -> &'static str {
        match (self.provider.as_str(), self.status) {
            ("opencode-go", ProviderStatus::NotInstalled) => NOT_READY,
            ("opencode-go", ProviderStatus::NotLoggedIn) => KEY_REFUSED,
            _ => self.status.label(),
        }
    }

    /// Whether routing may use it now: ready, not cooling down and not turned off.
    pub fn usable(&self) -> bool {
        self.status == ProviderStatus::Ready && self.cooldown.is_none() && !self.off
    }

    pub fn new(provider: &str, status: ProviderStatus) -> Self {
        Self {
            provider: provider.into(),
            status,
            plan: None,
            models: None,
            detail: String::new(),
            verified: true,
            cooldown: None,
            via: None,
            off: false,
        }
    }
}

/// The row's mark and the role its text is painted in: `●` ready (ink), `■` ready but held
/// at a usage limit (alert), `◌` needs a login or a key (decide: the person acts), `○` not
/// installed and `?` unknown (both faint). Providers are named, never coloured.
pub(crate) fn status_mark(status: ProviderStatus, cooling: bool) -> (&'static str, Role) {
    match (status, cooling) {
        (ProviderStatus::Ready, false) => ("●", Role::Ink),
        (ProviderStatus::Ready, true) => ("■", Role::Alert),
        (ProviderStatus::NotLoggedIn | ProviderStatus::NoKey | ProviderStatus::NoPlan, _) => ("◌", Role::Decide),
        (ProviderStatus::NotInstalled, _) => ("○", Role::Faint),
        (ProviderStatus::Unknown, _) => ("?", Role::Faint),
    }
}

/// [`status_mark`] for a row: `×` faint when the person turned it off.
pub(crate) fn row_mark(r: &AvailRow) -> (&'static str, Role) {
    if r.off {
        return ("×", Role::Faint);
    }
    status_mark(r.status, r.cooldown.is_some())
}

/// The providers on one line, each as its mark and name: `● claude  ◌ codex  ○ gemini`
/// (the same marks as [`providers_table`]), cut to `width`. For the startup banner.
pub fn provider_glyphs(rows: &[AvailRow], style: Style, width: usize) -> String {
    let lk = Look::new(style);
    let line = rows
        .iter()
        .map(|r| {
            let (mark, role) = row_mark(r);
            format!("{} {}", lk.paint(role, mark), lk.secondary(&r.provider))
        })
        .collect::<Vec<_>>()
        .join("  ");
    truncate_to_width(&line, clamp_width(width))
}

/// The table's columns after the name, in order: the CLI that runs it, whether it is logged
/// in, the plan. `—` where there is nothing to say.
pub(crate) fn columns(r: &AvailRow) -> [String; 3] {
    let cli = match r.status {
        ProviderStatus::NoKey => "api key".to_string(),
        _ => one_line(r.via.as_deref().unwrap_or(&r.provider)),
    };
    let login = match r.status {
        ProviderStatus::Ready | ProviderStatus::NoPlan => "yes",
        ProviderStatus::NotLoggedIn => "no",
        ProviderStatus::Unknown => "?",
        ProviderStatus::NotInstalled | ProviderStatus::NoKey => "—",
    };
    let plan = r.plan.as_deref().map_or("—".to_string(), one_line);
    [cli, login.to_string(), plan]
}

/// What the last column says: `ready` (and the models, when the login lists them), or why it
/// is not usable.
pub(crate) fn readiness(r: &AvailRow) -> String {
    if r.off {
        return format!("off — /providers {} on turns it back on", r.provider);
    }
    if r.status == ProviderStatus::Ready {
        return match r.models.as_deref() {
            None => "ready".to_string(),
            Some([]) => "no model it lists can be used now".to_string(),
            Some(models) => format!("ready · {}", one_line(&models.join(", "))),
        };
    }
    let detail = one_line(&r.detail);
    if detail.is_empty() || detail == r.label() {
        r.label().to_string()
    } else {
        format!("{} — {detail}", r.label())
    }
}

/// `/providers`: a sheet's top (`━━ PROVIDERS ──── 1 of 5 ready`), a faint header row, then one
/// aligned row per provider: mark (see [`status_mark`]), name, cli, login, plan, and whether
/// it is ready (or why not) cut to fit `width`, `(unverified)` when the probe was never
/// checked against the real CLI and `· cooling 2h 10m` while a usage limit holds it.
pub fn providers_table(rows: &[AvailRow], style: Style, width: usize) -> String {
    providers_table_in(rows, &Look::new(style), width)
}

fn providers_table_in(rows: &[AvailRow], lk: &Look, width: usize) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let width = clamp_width(width);
    let cols: Vec<[String; 3]> = rows.iter().map(columns).collect();
    let heads = ["cli", "login", "plan"];
    let name_w = rows.iter().map(|r| display_width(&r.provider)).max().unwrap_or(0);
    let col_w: Vec<usize> = (0..3).map(|i| cols.iter().map(|c| display_width(&c[i])).chain([display_width(heads[i])]).max().unwrap_or(0)).collect();
    let ready = rows.iter().filter(|r| r.usable()).count();
    let mut lines = vec![menu_top("providers", &format!("{ready} of {} ready", rows.len()), width, lk), String::new()];
    let mut head = format!("{}  ", " ".repeat(4 + name_w));
    for (h, w) in heads.iter().zip(&col_w) {
        head.push_str(&pad_to_width(h, *w));
        head.push_str("  ");
    }
    head.push_str("ready");
    lines.push(lk.faint(&truncate_to_width(&head, width)));
    for (r, c) in rows.iter().zip(&cols) {
        let cooling = r.cooldown.is_some() && !r.off;
        let (mark, role) = row_mark(r);
        let text_role = if cooling { Role::Ink } else { role };
        let mut prefix_plain = format!("{}{mark} {}  ", marker(false), pad_to_width(&r.provider, name_w));
        for (v, w) in c.iter().zip(&col_w) {
            prefix_plain.push_str(&pad_to_width(v, *w));
            prefix_plain.push_str("  ");
        }
        let unverified = if r.verified { "" } else { " (unverified)" };
        let cool = r.cooldown.as_deref().filter(|_| !r.off).map_or(String::new(), |left| format!(" · cooling {}", one_line(left)));
        let main_plain = readiness(r);
        let room = width.saturating_sub(display_width(&prefix_plain)).max(1);
        let suffix_w = display_width(unverified) + display_width(&cool);
        let (main_fit, show_suffix) = if display_width(&main_plain) + suffix_w <= room {
            (main_plain, true)
        } else if room >= suffix_w + 6 {
            (truncate_to_width(&main_plain, room - suffix_w), true)
        } else {
            (truncate_to_width(&main_plain, room), false)
        };
        let main_role = if r.status == ProviderStatus::Ready && r.models.is_some() && !cooling && !r.off { Role::Secondary } else { text_role };
        let body = prefix_plain[marker(false).len() + mark.len()..].to_string();
        let mut line = format!("{}{}{}{}", marker(false), lk.paint(role, mark), lk.paint(text_role, &body), lk.paint(main_role, &main_fit));
        if show_suffix {
            line.push_str(&lk.faint(unverified));
            line.push_str(&lk.alert(&cool));
        }
        lines.push(truncate_to_width(&line, width));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, ColorDepth, MIN_WIDTH};
    use crate::render::test_facts::*;

    fn truecolor() -> Look {
        Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn providers_table_layout() {
        let s = providers_table(&rows(), OFF, 80);
        assert_eq!(
            s,
            "━━ PROVIDERS ────────────────────────────────────────────────────── 0 of 5 ready\n\n              cli      login  plan    ready\n  ■ claude    claude   yes    max_5x  ready · cooling 2h 10m\n  ◌ codex     codex    no     —       not logged in — run codex login\n  ○ gemini    gemini   —      —       not installed\n  ◌ deepseek  api key  —      —       no key\n  ? grok      grok     ?      —       unknown (unverified)"
        );
        assert_eq!(providers_table(&[], OFF, 80), "");
    }

    #[test]
    fn providers_table_marks_and_models() {
        let mut ready = AvailRow::new("codex", ProviderStatus::Ready);
        ready.plan = Some("plus".into());
        ready.models = Some(vec!["gpt-6.1-sol".into(), "gpt-6-luna".into()]);
        let s = providers_table(&[ready.clone()], OFF, 80);
        assert_eq!(lines(&s)[3], "  ● codex  codex  yes    plus  ready · gpt-6.1-sol, gpt-6-luna");
        let mut unverified = ready;
        unverified.verified = false;
        assert!(providers_table(&[unverified], OFF, 80).ends_with("gpt-6-luna (unverified)"));
        let lk = truecolor();
        let styled = providers_table_in(&rows(), &lk, 100);
        assert!(styled.contains(&lk.alert("■")), "cooling down is the limit mark");
        assert!(styled.contains(&lk.decide("◌")), "a login to make is the person's to decide");
        assert!(styled.contains(&lk.faint("○")) && styled.contains(&lk.faint("?")));
        assert!(styled.contains(&lk.faint(" (unverified)")));
        assert!(styled.contains(&lk.alert(" · cooling 2h 10m")));
        assert_eq!(strip_ansi(&styled), providers_table(&rows(), OFF, 100));
        assert_eq!(strip_ansi(&providers_table(&rows(), ON, 100)), providers_table(&rows(), OFF, 100));
        let all = AvailRow::new("claude", ProviderStatus::Ready);
        assert!(providers_table_in(&[all], &lk, 80).contains(&lk.ink("●")));
    }

    #[test]
    fn opencode_go_is_never_called_not_installed_and_an_empty_list_is_not_ready() {
        let go = |status| AvailRow { detail: "why".into(), via: Some("claude".into()), ..AvailRow::new("opencode-go", status) };
        let line = |r: AvailRow| lines(&providers_table(&[r], OFF, 80))[3].to_string();
        assert_eq!(line(go(ProviderStatus::NotInstalled)), "  ○ opencode-go  claude  —      —     not ready — why");
        assert_eq!(line(go(ProviderStatus::NotLoggedIn)), "  ◌ opencode-go  claude  no     —     key refused — why");
        assert!(line(AvailRow { models: Some(Vec::new()), ..go(ProviderStatus::Ready) }).ends_with("no model it lists can be used now"));
    }

    #[test]
    fn providers_are_named_not_coloured() {
        let lk = truecolor();
        let s = providers_table_in(&rows(), &lk, 100);
        for hue in ["\x1b[32m", "\x1b[35m", "\x1b[34m", "\x1b[36m", "38;5;208"] {
            assert!(!s.contains(hue), "{hue:?} in {s:?}");
        }
        assert!(s.contains("38;2;"), "painted at all: {s:?}");
        let foreign = crate::render::look_tests::colours_outside(&s, crate::render::look::DARK);
        assert!(foreign.is_empty(), "only the palette's roles, never a provider's own colour: {foreign:?}");
    }

    #[test]
    fn providers_table_fits_every_width() {
        let mut long = AvailRow::new("codex", ProviderStatus::Ready);
        long.plan = Some("pro".into());
        long.models = Some((0..30).map(|i| format!("model-number-{i}")).collect());
        long.verified = false;
        long.cooldown = Some("3h 20m".into());
        let mut all = rows();
        all.push(long);
        for w in [0, 10, MIN_WIDTH, 25, 30, 40, 60, 80, 120] {
            for style in [ON, OFF] {
                for l in providers_table(&all, style, w).split('\n') {
                    assert!(display_width(l) <= clamp_width(w), "{l:?} at {w}");
                }
            }
        }
        let s = providers_table(&all[5..], OFF, 70);
        assert!(s.contains("…") && s.ends_with("(unverified) · cooling 3h 20m"), "{s}");
    }

    #[test]
    fn provider_glyphs_fit_on_one_line_and_use_the_table_marks() {
        let line = provider_glyphs(&rows(), OFF, 80);
        assert_eq!(line, "■ claude  ◌ codex  ○ gemini  ◌ deepseek  ? grok");
        assert!(display_width(&provider_glyphs(&rows(), OFF, 20)) <= 20);
        assert_eq!(strip_ansi(&provider_glyphs(&rows(), ON, 80)), line);
        assert!(provider_glyphs(&rows(), ON, 80).contains("\x1b["), "coloured when styled");
    }
}
