//! A session search hit list as printed, and the amber mark on the words that matched.

use kael_backend::ProviderId;
use kael_session::application::session_library::search::{project_name, Hit};
use crate::render::look::{Look, Role};
use crate::render::Style;
use crate::views::status_facts::startup::human_ago;

/// `text` in the `base` colour with every occurrence of the searched `words` (any case) in
/// amber: what was typed is what the person is deciding on. Plain text with colour off.
pub fn mark_hits(text: &str, words: &[String], lk: &Look, base: Role) -> String {
    let lower = text.to_lowercase();
    if words.is_empty() || lower.len() != text.len() {
        return lk.paint(base, text);
    }
    let mut hit = vec![false; text.len()];
    for w in words.iter().map(|w| w.to_lowercase()).filter(|w| !w.is_empty()) {
        let mut from = 0;
        while let Some(at) = lower[from..].find(&w) {
            let start = from + at;
            hit[start..start + w.len()].iter_mut().for_each(|h| *h = true);
            from = start + w.len();
        }
    }
    let paint = |on: bool, s: &str| if on { lk.decide(s) } else { lk.paint(base, s) };
    let (mut out, mut run, mut run_hit) = (String::new(), String::new(), false);
    for (i, c) in text.char_indices() {
        if hit[i] != run_hit && !run.is_empty() {
            out.push_str(&paint(run_hit, &run));
            run.clear();
        }
        run_hit = hit[i];
        run.push(c);
    }
    out.push_str(&paint(run_hit, &run));
    out
}

/// A hit list as printed: a faint number and the title, then faint facts (age, turns,
/// providers, folder, tags) and the matched line with the searched `words` in amber.
pub fn render_hits(hits: &[Hit], words: &[String], now_ms: u64, current_project: &str, style: Style) -> Vec<String> {
    let lk = Look::new(style);
    hits.iter()
        .enumerate()
        .flat_map(|(n, h)| {
            let e = &h.entry;
            let pin = if e.meta.pinned { lk.ink("★ ") } else { String::new() };
            let title: String = e.title().chars().filter(|c| !c.is_control()).take(70).collect();
            let turns = if e.saved.sessions.turns_shown() == 1 { "1 turn".to_string() } else { format!("{} turns", e.saved.sessions.turns_shown()) };
            let mut facts = vec![turns, human_ago(now_ms.saturating_sub(e.saved.saved_ms))];
            let providers: Vec<&str> = e.saved.sessions.providers_used().iter().map(ProviderId::as_str).collect();
            facts.push(providers.join("+"));
            if e.saved.project != current_project {
                facts.push(project_name(&e.saved.project));
            }
            facts.extend(e.meta.tags.iter().map(|t| format!("#{t}")));
            if e.meta.archived {
                facts.push("archived".to_string());
            }
            let number = lk.faint(&format!("{:>3}", n + 1));
            let mut rows = vec![
                format!("{number}  {pin}{}", mark_hits(&title, words, &lk, Role::Ink)),
                format!("     {}", lk.faint(&facts.join(" · "))),
            ];
            if let Some(s) = &h.snippet {
                let s: String = s.chars().filter(|c| !c.is_control()).collect();
                let s = s.strip_prefix("...").map_or(s.clone(), |rest| format!("…{rest}"));
                rows.push(format!("     {}", mark_hits(&s, words, &lk, Role::Secondary)));
            }
            rows
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ColorDepth;
    use kael_session::application::session_library::query::Query;
    use kael_session::application::session_library::scan_all;
    use kael_session::application::session_library::search::search;
    use kael_session::infrastructure::library_fixtures::{library, NOW};
    use kael_session::infrastructure::session_file::{self, DbSessions};

    #[test]
    fn rendered_hits_show_marks_and_the_matching_line() {
        let (state, a, _) = library("render");
        let query = Query::parse("lexer").unwrap();
        let hits = search(scan_all(&DbSessions, &state), &query, NOW);
        let text = render_hits(&hits, &query.words, NOW, &session_file::project_key(&a), Style::off()).join("\n");
        assert!(text.contains("  1  fix the lexer") && text.contains("24h ago") && text.contains("claude"), "{text}");
        assert!(!text.contains("proj-a"), "the current project is not repeated: {text}");
        assert!(!text.contains('\u{201c}'), "the matched line is not quoted: {text}");
        let elsewhere = render_hits(&hits, &query.words, NOW, "/other", Style::off()).join("\n");
        assert!(elsewhere.contains("proj-a"), "{elsewhere}");
    }

    #[test]
    fn the_searched_words_are_amber_and_nothing_else_is() {
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let amber = "38;2;226;174;76";
        let marked = mark_hits("the first Watch event", &["watch".into()], &lk, Role::Secondary);
        assert!(marked.contains(&format!("\x1b[{amber}mWatch")), "{marked:?}");
        assert_eq!(marked.matches(amber).count(), 1, "{marked:?}");
        assert!(!mark_hits("no match here", &["watch".into()], &lk, Role::Secondary).contains(amber));
        let plain = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        assert_eq!(mark_hits("the watch test", &["watch".into()], &plain, Role::Ink), "the watch test");
    }
}
