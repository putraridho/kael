//! `/cache` and `/effort`: the cache dashboard and the reasoning-effort setting. Pure
//! wording lives in [`kael_turn::domain::cache`], [`kael_routing::domain::warm_cache`] and [`kael_turn::domain::effort`]; this maps them onto the session.

use crate::repl::session::Repl;
use kael_backend::ProviderId;
use kael_routing::domain::warm_cache::{self, WarmCache};
use kael_shared::domain::wording::human_count;
use crate::render::look::{menu_top, section, Look};
use crate::render::truncate_to_width;
use crate::render::sheet;
use crate::render::text::count;
use kael_turn::domain::cache::{by_provider, per_turn, MissCause, TurnCache};
use kael_session::domain::session_log::SessionLog;
use kael_catalog::domain::model_table as catalog;
use kael_turn::domain::effort;
use kael_turn::domain::effort::EffortSetting;

impl Repl {
    /// `/cache`.
    pub(super) fn cache_text(&self) -> String {
        let width = sheet::sheet_width(self.console.width());
        dashboard(&self.log, self.engine.warm_cache().as_ref(), self.now(), &Look::new(self.out_style()), width)
    }

    /// Providers with at least one model that can run now.
    fn ready_providers(&self) -> Vec<ProviderId> {
        let usable = self.engine.runtime.usable(self.now());
        kael_shared::ALL_PROVIDERS.into_iter().filter(|p| catalog::models().iter().any(|m| m.provider == *p && usable.contains(m))).collect()
    }

    /// `/effort` with no argument shows the setting; with one, sets it.
    pub(super) fn effort(&mut self, setting: Option<EffortSetting>) {
        let Some(s) = setting else {
            let text = effort::effort_text(self.engine.effort(), self.engine.last_effort(), &self.ready_providers());
            return self.show_effort(&text);
        };
        self.engine.set_effort(s);
        self.remember_pref("effort", |dir| crate::app::preferences::save_effort(dir, s));
        let text = effort::effort_text(self.engine.effort(), self.engine.last_effort(), &self.ready_providers());
        self.page_out(&self.effort_sheet(&text));
    }
}

/// `/cache`: the dashboard, `width` wide. Providers under the title rule, then what is warm
/// now and the turns that missed, each under a section rule.
fn dashboard(log: &SessionLog, warm: Option<&WarmCache>, now_ms: u64, lk: &Look, width: usize) -> String {
    let rows = by_provider(log);
    if rows.is_empty() {
        return format!("  {}", lk.secondary("No cache data yet: no turn in this session reported token usage."));
    }
    let mut lines = vec![menu_top("cache by provider", &count(rows.len(), "provider"), width, lk)];
    for r in &rows {
        let row = format!(
            "{}  {}  {}",
            lk.ink(&format!("{:<10}", r.provider)),
            lk.secondary(&format!("hit {:>3}%  read {:>6}  rebuilt {:>6}", r.hit_percent(), human_count(r.read), human_count(r.rebuilt))),
            lk.faint(&format!("saved ~{} tokens of input cost", human_count(r.saved_tokens())))
        );
        lines.push(truncate_to_width(&row, width));
    }
    if let Some(w) = warm {
        let state = warm_cache::countdown(w, now_ms);
        lines.push(String::new());
        lines.push(section("warm now", "", width, lk));
        lines.push(truncate_to_width(&format!("{} {}", lk.ink(&format!("{} tokens cached", human_count(w.tokens))), lk.secondary(&format!("({}); {state}", w.tokens_basis.label()))), width));
        if let Some(warning) = warm_cache::expiry_warning(w, now_ms) {
            lines.push(truncate_to_width(&format!("{} {}", lk.decide("◆"), lk.ink(&warning)), width));
        }
    }
    let misses: Vec<TurnCache> = per_turn(log).into_iter().filter(|t| t.miss.is_some()).collect();
    if !misses.is_empty() {
        lines.push(String::new());
        lines.push(section("cache misses", &count(misses.len(), "turn"), width, lk));
        for m in misses.iter().rev().take(8).rev() {
            let why = m.miss.map_or("", MissCause::label);
            let row = format!(
                "{}  {}  {}",
                lk.secondary(&format!("turn {:<3} {}", m.turn, m.model)),
                lk.secondary(&format!("hit {:>3}%  rebuilt {:>6}", m.hit_percent(), human_count(m.rebuilt))),
                lk.ink(why)
            );
            lines.push(truncate_to_width(&row, width));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_routing::domain::cache_facts::CacheKey;
    use kael_shared::Usage;
    use kael_session::domain::session_log::TurnRecord;
    use kael_session::domain::turn_status::TurnStatus;

    fn usage(input: u64, cached: u64) -> Usage {
Usage { input_tokens: input, cached_input_tokens: cached, output_tokens: 1, context_tokens: None, ..Usage::default() }
    }

    fn rec(provider: ProviderId, model: &str, input: u64, cached: u64, ended_ms: u64) -> TurnRecord {
        TurnRecord {
            prompt: String::new(),
            answer: "a".into(),
            status: TurnStatus::Answered,
            model: format!("{provider} · {model}"),
            route: Some((provider, model.into())),
            usage: Some(usage(input, cached)),
            elapsed_ms: 1000,
            ended_ms,
            tool_calls: 0,
            verdict: None,
        }
    }

    fn log_of(turns: Vec<TurnRecord>) -> SessionLog {
        let mut log = SessionLog::default();
        turns.into_iter().for_each(|t| log.push(t));
        log
    }

    #[test]
    fn dashboard_shows_providers_warmth_and_misses() {
        let log = log_of(vec![rec(ProviderId::Claude, "sonnet", 40_000, 0, 1_000), rec(ProviderId::Claude, "sonnet", 45_000, 40_000, 5_000)]);
        let w = WarmCache::after_turn(
            &CacheKey::new(ProviderId::Claude, "sonnet", "Claude login"), &usage(45_000, 40_000), 5_000,
            None);
        let lk = Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let text = dashboard(&log, Some(&w), 5_000 + 250_000, &lk, 80);
        let rows: Vec<&str> = text.lines().collect();
        assert!(rows[0].starts_with("━━ CACHE BY PROVIDER ─") && rows[0].ends_with(" 1 provider"), "{text}");
        assert!(rows[1].starts_with("claude      hit  47%") && rows[1].contains("saved ~"), "{text}");
        assert!(text.contains("WARM NOW ─") && text.contains("expires in 50s"), "{text}");
        assert!(text.contains("CACHE MISSES ─") && text.contains("turn 1") && text.contains("first turn"), "{text}");
        assert!(text.lines().all(|l| crate::render::display_width(l) <= 80), "{text}");
        assert!(dashboard(&SessionLog::default(), None, 0, &lk, 80).contains("No cache data yet"));
    }
}
