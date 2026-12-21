//! The arguments of `/diff` and the checkpoint list `/diff --list` and `/rewind` print:
//! parsing and wording on the interface side, the scope itself is [`Scope`].

use kael_changes::application::diff_command::Scope;
use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::file_change::FileChange;
use crate::render::changes::line_counts;
use crate::render::diffview::TurnRow;
use crate::render::look::{marker, section, Look};
use crate::render::{truncate_to_width, Fold, Layout, Style};

/// `/diff [--turn N | --all | --list] [--split | --unified] [--full | --collapse]
/// [--review] [--export FILE] [file]`, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffArgs {
    pub scope: Scope,
    pub path: Option<String>,
    pub layout: Layout,
    /// `None` is the default fold (long files are cut).
    pub fold: Option<Fold>,
    pub review: bool,
    pub list: bool,
    pub export: Option<String>,
}

impl Default for DiffArgs {
    fn default() -> Self {
        Self { scope: Scope::Last, path: None, layout: Layout::Auto, fold: None, review: false, list: false, export: None }
    }
}

pub const USAGE: &str = "usage: /diff [--turn N | --all | --list] [--split | --unified] [--full | --collapse] [--review] [--export FILE] [file]";

/// Parse the text after `/diff`. Words that do not start with `--` make the file path
/// (joined, so a name with spaces works), and a path may follow flags in any order.
pub fn parse_args(rest: &str) -> Result<DiffArgs, String> {
    let mut args = DiffArgs::default();
    let mut path: Vec<&str> = Vec::new();
    let mut words = rest.split_whitespace();
    while let Some(w) = words.next() {
        match w {
            "--all" => args.scope = Scope::All,
            "--list" => args.list = true,
            "--split" | "--side-by-side" => args.layout = Layout::Split,
            "--unified" => args.layout = Layout::Unified,
            "--full" => args.fold = Some(Fold::Open),
            "--collapse" => args.fold = Some(Fold::Collapsed),
            "--review" => args.review = true,
            "--turn" => {
                let n = words.next().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).ok_or(USAGE)?;
                args.scope = Scope::Turn(n);
            }
            "--export" => args.export = Some(words.next().ok_or(USAGE)?.to_string()),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}; {USAGE}")),
            _ => path.push(w),
        }
    }
    if !path.is_empty() {
        args.path = Some(path.join(" "));
    }
    Ok(args)
}

/// The files a turn touched, worded for one row: `a.rs, b.rs, c.rs and 2 more`.
fn turn_files(s: &ChangeSummary) -> String {
    let names: Vec<&str> = s.files.iter().map(|f: &FileChange| f.path.as_str()).collect();
    if names.len() > 3 {
        format!("{} and {} more", names[..3].join(", "), names.len() - 3)
    } else {
        names.join(", ")
    }
}

/// The session's turns that changed files, newest first, for the `BY TURN` list of `/diff`.
pub fn turn_rows(history: &[ChangeSummary]) -> Vec<TurnRow> {
    history
        .iter()
        .enumerate()
        .rev()
        .map(|(i, s)| {
            let (a, r) = s.totals();
            TurnRow { number: i + 1, files: turn_files(s), added: a as usize, removed: r as usize }
        })
        .collect()
}

/// The turns as a timeline, newest at the top: `● now`, then one `● turn 3  a.rs +18 −4` per
/// turn joined by `│`, down to `○ start of session`. `selected` (a turn number) gets `▸ ` and
/// ink; the rest stay secondary. Empty for no turns.
pub fn turn_timeline(history: &[ChangeSummary], selected: Option<usize>, width: usize, lk: &Look) -> Vec<String> {
    if history.is_empty() {
        return Vec::new();
    }
    let num_w = history.len().to_string().len();
    let stem = format!("    {}", lk.rule_ink("│"));
    let mut rows = vec![format!("    {} {}", lk.faint("●"), lk.secondary("now"))];
    for row in turn_rows(history) {
        let chosen = selected == Some(row.number);
        let text = format!("turn {:<num_w$}  {}", row.number, row.files);
        let (dot, text) = if chosen { (lk.ink("●"), lk.ink(&text)) } else { (lk.faint("●"), lk.secondary(&text)) };
        let counts = line_counts(row.added, row.removed, lk);
        rows.push(stem.clone());
        rows.push(truncate_to_width(format!("  {}{dot} {text} {counts}", marker(chosen)).trim_end(), width));
    }
    rows.push(stem);
    rows.push(format!("    {} {}", lk.faint("○"), lk.faint("start of session")));
    rows
}

/// The checkpoint list `/diff --list` and `/rewind` print: a `TURNS` section over the
/// [`turn_timeline`], or a faint line when no turn changed files.
pub fn checkpoint_list(history: &[ChangeSummary], width: usize, style: Style) -> String {
    let lk = Look::new(style);
    if history.is_empty() {
        return lk.faint("  No turn of this session has changed files yet.");
    }
    let mut rows = vec![section("turns", &history.len().to_string(), width, &lk)];
    rows.extend(turn_timeline(history, None, width, &lk));
    rows.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_changes::domain::file_change::ChangeStatus;

    fn summary(before: &str, after: &str, file: &str) -> ChangeSummary {
        let f = FileChange { path: file.into(), status: ChangeStatus::Modified, added: 2, removed: 1, old_path: None };
        ChangeSummary { files: vec![f], before: before.into(), after: after.into(), ..ChangeSummary::default() }
    }

    #[test]
    fn arguments_mix_flags_and_a_path_with_spaces() {
        assert_eq!(parse_args("").unwrap(), DiffArgs::default());
        let a = parse_args("--turn 2 --split my notes/a b.md --export out.patch").unwrap();
        assert_eq!((a.scope, a.layout, a.path.as_deref(), a.export.as_deref()), (Scope::Turn(2), Layout::Split, Some("my notes/a b.md"), Some("out.patch")));
        let b = parse_args("--all --full --review").unwrap();
        assert_eq!((b.scope, b.fold, b.review), (Scope::All, Some(Fold::Open), true));
        assert_eq!(parse_args("--collapse --list").unwrap().fold, Some(Fold::Collapsed));
    }

    #[test]
    fn bad_arguments_say_what_is_accepted() {
        for bad in ["--turn", "--turn 0", "--turn x", "--export", "--bogus"] {
            let e = parse_args(bad).unwrap_err();
            assert!(e.contains("usage: /diff"), "{bad}: {e}");
        }
    }

    #[test]
    fn the_checkpoint_list_is_a_timeline_of_numbered_turns() {
        let h = [summary("t0", "t1", "a.rs"), summary("t1", "t2", "b.rs")];
        let out = checkpoint_list(&h, 40, Style::off());
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            [
                "TURNS ──────────────────────────────── 2",
                "    ● now",
                "    │",
                "    ● turn 2  b.rs +2 −1",
                "    │",
                "    ● turn 1  a.rs +2 −1",
                "    │",
                "    ○ start of session",
            ]
        );
        assert!(checkpoint_list(&[], 40, Style::off()).contains("No turn"));
    }

    #[test]
    fn the_timeline_marks_the_chosen_turn_and_fits_the_width() {
        let h = [summary("t0", "t1", "a.rs"), summary("t1", "t2", "a_very_long_file_name_indeed.rs")];
        let lk = Look::with(Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let rows = turn_timeline(&h, Some(1), 30, &lk);
        assert_eq!(rows[4], "  ▸ ● turn 1  a.rs +2 −1");
        assert!(rows.iter().all(|r| crate::render::display_width(r) <= 30), "{rows:?}");
        assert_eq!(turn_rows(&h)[0].number, 2, "newest first");
    }
}
