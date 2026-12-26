//! The header row and the router text on its right.

use super::theme::Theme;
use crate::app::screen_state::App;
use crate::render::display_width;
use crate::render::look::{self, Look};
use crate::views::status_facts::startup::keep_tail;

/// The brand at the header's left edge.
const BRAND: &str = "kael";
/// Between two router facts on the right.
const DOT: &str = " · ";
/// The folder is never cut below this many columns; under it the folder is left off whole.
const MIN_PLACE: usize = 8;

/// The header row, threaded with rules: where you are on the left,
/// `KAEL ── ~/Playground/kael ── main ±3 ── “name” ──────`, and what the router has on the
/// right, `auto · claude 32% · codex 71% · context 12%`. A chat of a provider's own app that is
/// only read says so before its name: `reading · Codex`.
///
/// Narrow, the router's side drops its least important facts first (orchestrate, then the
/// subscriptions from the last), and the folder gives way from its front (`…/project`): the
/// branch, the session's name and the route are what a glance looks for.
pub(super) fn header_row(app: &App, w: usize, th: &Theme, panel: bool) -> String {
    let lk = Look::new(th.0);
    let branch = app.git.clone().unwrap_or_default();
    let name = app.session_name.as_ref().map(|n| format!("\u{201c}{n}\u{201d}")).unwrap_or_default();
    let reading = app.reading.map(|app| format!("reading{DOT}{app}")).unwrap_or_default();
    let part = |s: &str| if s.is_empty() { 0 } else { 4 + display_width(s) };
    let fixed = display_width(BRAND) + part(&branch) + part(&reading) + part(&name) + 4;
    let right = router_text(app, &lk, w.saturating_sub(fixed + 4 + MIN_PLACE), panel);
    let room = w.saturating_sub(fixed + display_width(&right) + 4);
    let place = if room >= MIN_PLACE { keep_tail(&app.place, room) } else { String::new() };
    let parts: Vec<&str> = [place.as_str(), &branch, &reading, &name].into_iter().filter(|p| !p.is_empty()).collect();
    look::header(BRAND, &parts, &right, w, &lk)
}

/// One fact on the router's side and how readily it gives way when the row is narrow (higher
/// goes first).
struct Fact {
    text: String,
    drop: u8,
}

/// How turns are routed, what each subscription has left and how full the context window is,
/// `auto · claude 32% · codex 71% · gemini (agy) cooling 1h20m · workers on · context 12%`,
/// cut to `room` columns by leaving off whole facts. A plan window at 80% or more is amber: the
/// person decides (move off it). The context says what happens as it fills, as the panel does
/// ([`super::side_panel::compaction`]): amber only when `/compact` is the person's to run.
/// With the side panel up (`panel`) the plans and the context are left out: they are its PLANS
/// and CONTEXT, and are said once.
fn router_text(app: &App, lk: &Look, room: usize, panel: bool) -> String {
    let mut facts = vec![Fact { text: app.route.clone(), drop: 0 }];
    let shown = if panel { &[][..] } else { app.providers.as_slice() };
    for (i, p) in shown.iter().enumerate() {
        let via = p.via.as_deref().filter(|v| *v != p.name).map(|v| format!(" ({v})")).unwrap_or_default();
        let window = p.window.as_deref().map(|w| format!(" {w}")).unwrap_or_default();
        let left = match (&p.cooling, p.used) {
            (Some(left), _) => format!(" cooling {left}"),
            (None, Some(u)) if u >= 80 => format!(" {}", lk.decide(&format!("{u}%{window}"))),
            (None, Some(u)) => format!(" {u}%{window}"),
            (None, None) => p.credit.as_ref().map(|c| format!(" {c}")).unwrap_or_default(),
        };
        let drop = u8::try_from(i + 1).unwrap_or(u8::MAX).min(u8::MAX - 1);
        facts.push(Fact { text: format!("{}{via}{left}", p.name), drop });
    }
    if app.providers.is_empty() {
        facts.push(Fact { text: lk.decide("no provider ready · /doctor"), drop: 0 });
    }
    if app.orchestrate {
        facts.push(Fact { text: "workers on".into(), drop: u8::MAX });
    }
    if let Some(pct) = app.context.filter(|_| !panel) {
        use super::side_panel::Compaction;
        let text = match super::side_panel::compaction(app, pct) {
            Some(Compaction::ByHand) => lk.decide(&format!("context {pct}% · /compact")),
            Some(Compaction::At(at)) => format!("context {pct}% · compacts at {at}%"),
            Some(Compaction::Next) => format!("context {pct}% · compacts before next message"),
            None => format!("context {pct}%"),
        };
        facts.push(Fact { text, drop: 0 });
    }
    let join = |facts: &[Fact]| facts.iter().map(|f| f.text.as_str()).collect::<Vec<_>>().join(DOT);
    while display_width(&join(&facts)) > room {
        match facts.iter().enumerate().filter(|(_, f)| f.drop > 0).max_by_key(|(_, f)| f.drop) {
            Some((i, _)) => {
                facts.remove(i);
            }
            None => break,
        }
    }
    join(&facts)
}
