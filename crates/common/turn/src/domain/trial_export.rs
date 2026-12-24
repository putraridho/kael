//! What a routing trial hands back: its audit lines cut down to numbers and a few fixed words
//! (`kael trial export`), and the comparison of the two sides (`kael trial report`).
//!
//! Nothing free-form leaves: no prompt, no answer, no reason, no folder, no model name. A
//! folder becomes the order it first appears in, a session its order, a time the day of the
//! trial (0 for the first day). The person reads the file before they send it; nothing is sent.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use kael_shared::domain::acceptance::Acceptance;
use kael_shared::domain::audit::{Entry, Event, Outcome, Surface, Verdict};
use kael_shared::domain::trial::{Arm, Judge, Override};
use kael_shared::ProviderId;

const DAY_MS: u64 = 86_400_000;

/// One trial turn, as exported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRow {
    /// Days since the first exported turn.
    pub day: u32,
    /// The session's order among the exported sessions, from 1.
    pub session: u32,
    /// The folder's order among the exported folders, from 1.
    pub repo: u32,
    pub surface: Surface,
    pub arm: Arm,
    pub judge: Option<Judge>,
    pub overridden: Option<Override>,
    pub switched_provider: bool,
    /// The provider that answered or failed last; `None` when no model ran or it is not one Kael knows.
    pub provider: Option<ProviderId>,
    pub outcome: Outcome,
    /// The folder has its own trial check.
    pub measured: bool,
    pub verdict: Option<Verdict>,
    pub acceptance: Acceptance,
    pub retries: u32,
    pub elapsed_ms: u64,
    pub verify_ms: u64,
    pub in_tokens: u64,
    pub out_tokens: u64,
    pub cached_tokens: u64,
    pub spent_tokens: u64,
    pub tool_calls: u32,
}

/// The trial turns among `entries`, oldest first, cut down to [`ExportRow`]s. Lines outside a
/// trial, and lines that are not turns, are left out.
pub fn export_rows(entries: &[Entry]) -> Vec<ExportRow> {
    let mut trial: Vec<&Entry> = entries.iter().filter(|e| matches!(&e.event, Event::Turn { trial, .. } if trial.arm != Arm::Off)).collect();
    trial.sort_by_key(|e| e.ts_ms);
    let first_ms = trial.first().map_or(0, |e| e.ts_ms);
    let mut sessions: HashMap<u64, u32> = HashMap::new();
    let mut repos: HashMap<&str, u32> = HashMap::new();
    trial
        .into_iter()
        .filter_map(|e| {
            let Event::Turn { model, outcome, elapsed_ms, in_tokens, out_tokens, cached_tokens, tool_calls, verdict, quality, surface, trial, .. } = &e.event else { return None };
            let next = sessions.len() as u32 + 1;
            let session = *sessions.entry(trial.session).or_insert(next);
            let next = repos.len() as u32 + 1;
            let repo = *repos.entry(e.project.as_str()).or_insert(next);
            Some(ExportRow {
                day: (e.ts_ms.saturating_sub(first_ms) / DAY_MS) as u32,
                session,
                repo,
                surface: *surface,
                arm: trial.arm,
                judge: trial.judge,
                overridden: trial.overridden,
                switched_provider: trial.switched_provider,
                provider: model.split(" · ").next().and_then(|p| p.parse().ok()),
                outcome: *outcome,
                measured: trial.measured.unwrap_or(false),
                verdict: *verdict,
                acceptance: quality.acceptance,
                retries: quality.retries,
                elapsed_ms: *elapsed_ms,
                verify_ms: quality.verify_ms,
                in_tokens: *in_tokens,
                out_tokens: *out_tokens,
                cached_tokens: *cached_tokens,
                spent_tokens: quality.spent_tokens,
                tool_calls: *tool_calls,
            })
        })
        .collect()
}

/// Exports from several machines as one: each file's sessions and folders keep their own
/// numbers, moved past the files before it, so two machines' "session 1" stay two sessions.
pub fn merge_exports(files: Vec<Vec<ExportRow>>) -> Vec<ExportRow> {
    let (mut sessions, mut repos) = (0u32, 0u32);
    let mut out = Vec::new();
    for file in files {
        let (s, r) = (file.iter().map(|x| x.session).max().unwrap_or(0), file.iter().map(|x| x.repo).max().unwrap_or(0));
        out.extend(file.into_iter().map(|x| ExportRow { session: x.session + sessions, repo: x.repo + repos, ..x }));
        sessions += s;
        repos += r;
    }
    out
}

/// The numbers of one side of the trial (or one side on one front end).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub sessions: usize,
    pub turns: usize,
    pub answered: usize,
    pub overridden: usize,
    /// Sessions with at least one override.
    pub sessions_overridden: usize,
    pub switched: usize,
    pub judged_by_jev: usize,
    /// Turns in measured folders whose check gave a verdict, and how many passed.
    pub verdicts: usize,
    pub passed: usize,
    pub accepted: usize,
    pub median_elapsed_ms: u64,
    pub tokens_per_turn: u64,
}

/// The tally of `rows`.
pub fn tally<'a>(rows: impl IntoIterator<Item = &'a ExportRow>) -> Tally {
    let rows: Vec<&ExportRow> = rows.into_iter().collect();
    let mut t = Tally { turns: rows.len(), ..Tally::default() };
    let mut sessions = BTreeSet::new();
    let mut overriding = BTreeSet::new();
    let mut elapsed: Vec<u64> = Vec::new();
    let mut tokens = 0u64;
    for r in &rows {
        sessions.insert((r.session, r.arm as u8));
        t.answered += usize::from(r.outcome == Outcome::Answered);
        if r.overridden.is_some() {
            t.overridden += 1;
            overriding.insert(r.session);
        }
        t.switched += usize::from(r.switched_provider);
        t.judged_by_jev += usize::from(r.judge == Some(Judge::Jev));
        if r.measured {
            if let Some(v) = r.verdict {
                t.verdicts += 1;
                t.passed += usize::from(v == Verdict::Passed);
            }
        }
        t.accepted += usize::from(r.acceptance == Acceptance::Accepted);
        elapsed.push(r.elapsed_ms);
        tokens += r.in_tokens + r.out_tokens;
    }
    t.sessions = sessions.len();
    t.sessions_overridden = overriding.len();
    elapsed.sort_unstable();
    t.median_elapsed_ms = elapsed.get(elapsed.len() / 2).copied().unwrap_or(0);
    t.tokens_per_turn = if rows.is_empty() { 0 } else { tokens / rows.len() as u64 };
    t
}

fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        "-".to_string()
    } else {
        format!("{:.0}%", 100.0 * part as f64 / whole as f64)
    }
}

fn arm_name(arm: Arm) -> &'static str {
    match arm {
        Arm::Off => "off",
        Arm::Control => "control (your usual model)",
        Arm::Treatment => "treatment (auto)",
    }
}

fn tally_line(label: &str, t: &Tally) -> String {
    format!(
        "  {label:<28} {} sessions · {} turns · answered {} · overridden {} of turns, {} of sessions · switched {} · judged by Jev {} · check passed {} of {} · accepted {} · median {:.1}s · {} tokens a turn",
        t.sessions,
        t.turns,
        share(t.answered, t.turns),
        share(t.overridden, t.turns),
        share(t.sessions_overridden, t.sessions),
        share(t.switched, t.turns),
        share(t.judged_by_jev, t.turns),
        share(t.passed, t.verdicts),
        t.verdicts,
        share(t.accepted, t.turns),
        t.median_elapsed_ms as f64 / 1000.0,
        t.tokens_per_turn,
    )
}

/// `kael trial report`: each side's numbers, each side on each front end, the treatment's
/// overrides before and after day 3, and the folders with no check of their own.
pub fn report_text(rows: &[ExportRow]) -> String {
    if rows.is_empty() {
        return "  No trial turns yet: set JEV_TRIAL to your usual model (for example JEV_TRIAL=claude:sonnet) and work as usual.".to_string();
    }
    let days = rows.iter().map(|r| r.day).max().unwrap_or(0) + 1;
    let mut lines = vec![format!("  Routing trial: {} turns over {days} day{}", rows.len(), if days == 1 { "" } else { "s" })];
    for arm in [Arm::Control, Arm::Treatment] {
        let side: Vec<&ExportRow> = rows.iter().filter(|r| r.arm == arm).collect();
        lines.push(tally_line(arm_name(arm), &tally(side.iter().copied())));
        for (surface, name) in [(Surface::Tui, "terminal"), (Surface::Acp, "editor")] {
            let on: Vec<&ExportRow> = side.iter().copied().filter(|r| r.surface == surface).collect();
            if !on.is_empty() && on.len() != side.len() {
                lines.push(tally_line(&format!("  in the {name}"), &tally(on)));
            }
        }
    }
    let auto: Vec<&ExportRow> = rows.iter().filter(|r| r.arm == Arm::Treatment).collect();
    let (early, late): (Vec<&ExportRow>, Vec<&ExportRow>) = auto.iter().partition(|r| r.day < 3);
    if !late.is_empty() {
        lines.push(format!(
            "  Auto overridden in days 1 to 3: {} of turns; from day 4 on: {} of turns",
            share(early.iter().filter(|r| r.overridden.is_some()).count(), early.len()),
            share(late.iter().filter(|r| r.overridden.is_some()).count(), late.len()),
        ));
    }
    let mut measured: BTreeMap<u32, bool> = BTreeMap::new();
    for r in rows {
        *measured.entry(r.repo).or_insert(true) &= r.measured;
    }
    let unmeasured: Vec<String> = measured.iter().filter(|(_, m)| !**m).map(|(repo, _)| format!("folder {repo}")).collect();
    if unmeasured.is_empty() {
        lines.push(format!("  Every folder ({}) has its own check.", measured.len()));
    } else {
        lines.push(format!(
            "  Unmeasured (turns without a .kael/trial-check, so their pass rate is left out): {} of {} folders: {}",
            unmeasured.len(),
            measured.len(),
            unmeasured.join(", ")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_shared::domain::acceptance::Quality;
    use kael_shared::domain::trial::TrialFacts;
    use kael_shared::Measurement;

    fn turn(ts_ms: u64, project: &str, trial: TrialFacts, model: &str, outcome: Outcome, verdict: Option<Verdict>) -> Entry {
        Entry {
            ts_ms,
            project: project.into(),
            event: Event::Turn {
                model: model.into(),
                outcome,
                measurement: Measurement::Reported,
                elapsed_ms: 1000,
                in_tokens: 10,
                out_tokens: 5,
                prompt: "SECRET prompt about /home/me/payroll".into(),
                cached_tokens: 2,
                context_tokens: 0,
                tool_calls: 3,
                verdict,
                quality: Quality { acceptance: if verdict == Some(Verdict::Passed) { Acceptance::Accepted } else { Acceptance::Unverified }, ..Quality::default() },
                why: Some("SECRET reason".into()),
                surface: Surface::Tui,
                trial,
                route: None,
            },
        }
    }

    fn side(arm: Arm, session: u64) -> TrialFacts {
        TrialFacts { arm, session, judge: Some(Judge::Jev), measured: Some(true), ..TrialFacts::default() }
    }

    #[test]
    fn only_trial_turns_are_exported_and_nothing_free_form_survives() {
        let entries = vec![
            turn(5 * DAY_MS, "/home/me/payroll", side(Arm::Control, 900), "codex · gpt-6.1-sol", Outcome::Answered, Some(Verdict::Passed)),
            turn(DAY_MS, "/home/me/other", TrialFacts::default(), "claude · claude-sonnet-5-5", Outcome::Answered, None),
            Entry { ts_ms: 2, project: "/x".into(), event: Event::Export { path: "/secret".into() } },
            turn(2 * DAY_MS, "/home/me/web", side(Arm::Treatment, 400), "mystery · model", Outcome::Failed, None),
        ];
        let rows = export_rows(&entries);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].day, rows[0].session, rows[0].repo, rows[0].arm, rows[0].provider), (0, 1, 1, Arm::Treatment, None));
        assert_eq!((rows[1].day, rows[1].session, rows[1].repo, rows[1].provider), (3, 2, 2, Some(ProviderId::Codex)));
        let shown = format!("{rows:?}");
        for secret in ["SECRET", "payroll", "/home", "gpt-6.1", "900", "400"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
    }

    #[test]
    fn one_session_and_one_folder_keep_one_number() {
        let entries: Vec<Entry> = (0..4).map(|i| turn(i, if i < 2 { "/a" } else { "/b" }, side(Arm::Control, 7), "claude · m", Outcome::Answered, None)).collect();
        let rows = export_rows(&entries);
        assert!(rows.iter().all(|r| r.session == 1));
        assert_eq!(rows.iter().map(|r| r.repo).collect::<Vec<_>>(), [1, 1, 2, 2]);
    }

    #[test]
    fn the_tally_counts_overrides_by_turn_and_by_session_and_verdicts_only_where_measured() {
        let mut a = side(Arm::Treatment, 1);
        a.overridden = Some(Override::Message);
        let mut unmeasured = side(Arm::Treatment, 2);
        unmeasured.measured = Some(false);
        let entries = vec![
            turn(0, "/a", a, "claude · m", Outcome::Answered, Some(Verdict::Passed)),
            turn(1, "/a", side(Arm::Treatment, 1), "claude · m", Outcome::Answered, Some(Verdict::Failed)),
            turn(2, "/b", unmeasured, "codex · m", Outcome::Failed, Some(Verdict::Passed)),
        ];
        let t = tally(&export_rows(&entries));
        assert_eq!((t.sessions, t.turns, t.answered, t.overridden, t.sessions_overridden), (2, 3, 2, 1, 1));
        assert_eq!((t.verdicts, t.passed, t.accepted), (2, 1, 2));
        assert_eq!((t.median_elapsed_ms, t.tokens_per_turn), (1000, 15));
    }

    #[test]
    fn the_report_compares_the_sides_and_names_unmeasured_folders_by_number() {
        let mut no_check = side(Arm::Treatment, 3);
        no_check.measured = Some(false);
        let mut overridden = side(Arm::Treatment, 4);
        overridden.overridden = Some(Override::Command);
        let entries = vec![
            turn(0, "/home/me/a", side(Arm::Control, 1), "claude · m", Outcome::Answered, Some(Verdict::Passed)),
            turn(1, "/home/me/a", side(Arm::Treatment, 2), "codex · m", Outcome::Answered, None),
            turn(DAY_MS, "/home/me/b", no_check, "codex · m", Outcome::Answered, None),
            turn(4 * DAY_MS, "/home/me/a", overridden, "codex · m", Outcome::Answered, None),
        ];
        let text = report_text(&export_rows(&entries));
        assert!(text.contains("4 turns over 5 days"), "{text}");
        assert!(text.contains("control (your usual model)") && text.contains("treatment (auto)"), "{text}");
        assert!(text.contains("days 1 to 3: 0% of turns; from day 4 on: 100% of turns"), "{text}");
        assert!(text.contains("1 of 2 folders: folder 2"), "{text}");
        assert!(!text.contains("/home"), "{text}");
        assert!(report_text(&[]).contains("No trial turns yet"));
        let one_day = report_text(&export_rows(&entries[..1]));
        assert!(one_day.contains("1 turns over 1 day\n"), "{one_day}");
    }

    #[test]
    fn a_side_on_both_front_ends_is_split_by_front_end() {
        let mut editor = turn(1, "/a", side(Arm::Control, 1), "claude · m", Outcome::Answered, None);
        if let Event::Turn { surface, .. } = &mut editor.event {
            *surface = Surface::Acp;
        }
        let entries = vec![turn(0, "/a", side(Arm::Control, 1), "claude · m", Outcome::Answered, None), editor];
        let text = report_text(&export_rows(&entries));
        assert!(text.contains("in the terminal") && text.contains("in the editor"), "{text}");
    }

    #[test]
    fn a_folder_with_any_unmeasured_turn_counts_as_unmeasured() {
        let mut no_check = side(Arm::Treatment, 2);
        no_check.measured = Some(false);
        let entries = vec![turn(0, "/a", side(Arm::Control, 1), "claude · m", Outcome::Answered, None), turn(1, "/a", no_check, "codex · m", Outcome::Answered, None)];
        let text = report_text(&export_rows(&entries));
        assert!(text.contains("1 of 1 folders: folder 1"), "{text}");
    }

    #[test]
    fn merged_exports_keep_each_machines_sessions_and_folders_apart() {
        let one = export_rows(&[turn(0, "/a", side(Arm::Control, 9), "claude · m", Outcome::Answered, None)]);
        let merged = merge_exports(vec![one.clone(), one]);
        assert_eq!(merged.iter().map(|r| (r.session, r.repo)).collect::<Vec<_>>(), [(1, 1), (2, 2)]);
        assert_eq!(tally(&merged).sessions, 2);
    }
}
