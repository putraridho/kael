//! The tool-approval question, its answer line, the "denied without asking" hint and the
//! `/permissions` screen.

use kael_shared::domain::kbd::cap;
use kael_approval::domain::listing::WaitingFolder;
use kael_approval::domain::visible_text::visible;
use std::path::Path;

use crate::render::changes::relativize_paths;
use crate::render::diffview::edit_lines::paint_edit_lines;
use kael_approval::domain::always_plan::Settled;
use crate::render::style::Style;
use crate::render::text::one_line;
use crate::render::look::{self, Look};
use crate::render::width::{char_width, clamp_width, display_width, truncate_to_width};

/// The most rows of input the question prints itself; more goes through the pager, so that
/// the whole of it is on screen before a key approves it.
const MAX_INLINE_ROWS: usize = 20;

/// Rows of a long input kept in the question next to the pager's.
const PEEK_ROWS: usize = 6;

/// Tools whose input lines are `- old` / `+ new` pairs, drawn as a diff.
fn is_edit(tool: &str) -> bool {
    matches!(tool, "Edit" | "MultiEdit" | "NotebookEdit" | "codex_apply_patch")
}

/// What to ask. `lines` is everything the answer approves, already safe to print and with
/// paths already shortened where that is safe (see `permissions::review`); it is printed as
/// it is (wrapped, never cut, never rewritten), so what is approved is what runs.
pub struct Question<'a> {
    pub tool: &'a str,
    /// Facts about the call that are not its input, printed apart from the input rows.
    pub notes: &'a [String],
    pub lines: &'a [String],
    /// What the `a` choice would save (`Bash(cargo test:*)`); `None` when it is not offered.
    pub always: Option<&'a str>,
    /// A line under the choices: why `a` is missing, or what it would also allow.
    pub note: Option<&'a str>,
    pub style: Style,
    pub width: usize,
}

/// A laid-out question.
pub struct Prompt {
    /// What to print once everything the answer approves has been shown. When the input is
    /// long this keeps its first rows and says that the pager showed the rest.
    pub text: String,
    /// For a long input, all of it (the question's title and every row): the caller pages
    /// it, or, with no pager to run, prints it and then [`Prompt::tail`] instead of
    /// [`Prompt::text`].
    pub full: Option<String>,
    /// The choices, the note and the keys.
    pub tail: String,
}

/// The title of an approval question, the same on the full screen and in the console:
/// `allow this command?` for a shell command, `merge these changes?` for a worker's, `allow Edit?` for another tool, and
/// `w1 · codex asks` when a worker (`id`, `provider`) is the one asking.
pub fn approval_title(tool: &str, asker: Option<(&str, &str)>) -> String {
    match asker {
        Some((id, provider)) => format!("{id} · {provider} asks"),
        None if tool == "Bash" => "allow this command?".to_string(),
        None if tool == "mcp__kael__merge" => "merge these changes?".to_string(),
        None => format!("allow {tool}?"),
    }
}

/// `text` as rows of at most `width` columns, cut by display width and never dropped. Every
/// character is kept, so a row break is the only change.
pub(crate) fn wrap_hard(text: &str, width: usize) -> Vec<String> {
    let (mut rows, mut row, mut used) = (Vec::new(), String::new(), 0);
    for c in text.chars() {
        let w = char_width(c);
        if used + w > width && !row.is_empty() {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
        row.push(c);
        used += w;
    }
    rows.push(row);
    rows
}

/// The choices as keycaps, `[y] Allow once   [a] Always for Bash(ls:*)   [n] No`, on one row
/// when they fit and one per row (each wrapped, never cut) when they do not: the keys that
/// answer must always be on screen whole.
fn choice_rows(always: Option<&str>, width: usize, lk: &Look) -> Vec<String> {
    let mut items = vec![("y", "Allow once".to_string())];
    if let Some(label) = always {
        items.push(("a", format!("Always for {}", one_line(label))));
    }
    items.push(("n", "No".to_string()));
    let plain = |(k, label): &(&str, String)| format!("[{k}] {label}");
    let one: Vec<String> = items.iter().map(plain).collect();
    let paint = |(k, label): &(&str, String)| format!("{} {}", lk.keycap(k), lk.secondary(label));
    if display_width(&one.join("   ")) <= width {
        return vec![items.iter().map(paint).collect::<Vec<_>>().join("   ")];
    }
    items
        .iter()
        .flat_map(|(k, label)| {
            let rows = wrap_hard(label, width.saturating_sub(4).max(1));
            rows.into_iter().enumerate().map(move |(i, r)| if i == 0 { format!("{} {}", lk.keycap(k), lk.secondary(&r)) } else { format!("    {}", lk.secondary(&r)) })
        })
        .collect()
}

/// The question for one tool call, shaped like the full screen's approval card: the amber
/// title rule (`── ALLOW THIS COMMAND? ───`), the call's options in secondary, every row of
/// the input wrapped to the width in ink (a faint gutter marks where a line starts, `│`, and
/// where one only continues, `┆`), then the choices as keycaps, the note in amber and the
/// keys. Nothing is cut: an input of more than a screenful comes as [`Prompt::full`] too.
pub fn permission_prompt(q: &Question) -> Prompt {
    let (style, width) = (q.style, clamp_width(q.width).saturating_sub(1));
    let lk = Look::new(style);
    let lines = q.lines;
    let join = |parts: &[&[String]]| parts.iter().flat_map(|p| p.iter()).map(String::as_str).collect::<Vec<_>>().join("\n");

    let text_width = width.saturating_sub(2).max(1);
    let painted = if is_edit(q.tool) { paint_edit_lines(lines, style) } else { vec![None; lines.len()] };
    let rows: Vec<String> = lines
        .iter()
        .zip(&painted)
        .flat_map(|(l, paint)| {
            let rows = wrap_hard(l, text_width);
            let whole = paint.as_ref().filter(|_| rows.len() == 1);
            let lk = &lk;
            rows.into_iter().enumerate().map(move |(i, r)| {
                let bar = lk.faint(if i == 0 { "\u{2502} " } else { "\u{2506} " });
                match (whole, l.chars().next()) {
                    (Some(p), _) => format!("{bar}{p}"),
                    (None, Some('-')) if paint.is_some() => format!("{bar}{}", lk.alert(&r)),
                    (None, Some('+')) if paint.is_some() => format!("{bar}{}", lk.added(&r)),
                    _ => format!("{bar}{}", lk.ink(&r)),
                }
            })
        })
        .collect();
    let mut top = vec![look::decide_rule(&approval_title(&one_line(q.tool), None), "", width, &lk)];
    if !q.notes.is_empty() {
        top.extend(wrap_hard(&format!("options: {}", q.notes.join(" ")), width).into_iter().map(|r| lk.secondary(&r)));
    }
    let mut tail_rows = choice_rows(q.always, width, &lk);
    if let Some(n) = q.note {
        tail_rows.extend(wrap_hard(&one_line(n), width).into_iter().map(|r| lk.decide(&r)));
    }
    tail_rows.push(look::keys(&[(cap::ESC, "no"), (cap::CTRL_C, "stop the turn")], width, &lk));
    let tail = tail_rows.join("\n");
    if rows.len() <= MAX_INLINE_ROWS {
        return Prompt { text: join(&[&top, &rows, std::slice::from_ref(&tail)]), full: None, tail };
    }
    let more = lk.faint(&format!(
        "\u{2026} {} more rows ({} lines in all): the pager above showed all of it",
        rows.len() - PEEK_ROWS,
        lines.len()
    ));
    let text = join(&[&top, &rows[..PEEK_ROWS], &[more], std::slice::from_ref(&tail)]);
    Prompt { text, full: Some(join(&[&top, &rows])), tail }
}

/// What the answer to an approval question looks like once the engine has settled it: a quiet
/// secondary line with its mark (`✓ allowed`, `✗ denied`), "always" only for what was really
/// saved, and a failed save in words on a second line.
pub fn permission_answered(settled: &Settled, style: Style) -> String {
    let lk = Look::new(style);
    let ok = |rest: &str| format!("{} {}", lk.added("\u{2713}"), lk.secondary(rest));
    let quiet = |mark: &str, rest: &str| lk.secondary(&format!("{mark} {rest}"));
    match settled {
        Settled::Allowed => ok("allowed"),
        Settled::Remembered(always) => ok(&format!("allowed, and always in this project: {}", one_line(&always.label()))),
        Settled::NotSaved(e) => format!("{}\n{}", ok("allowed"), lk.alert(&one_line(&format!("[permissions] {e}; allowed this once, nothing was saved")))),
        Settled::Denied(_) => quiet("\u{2717}", "denied"),
        Settled::Stopped => quiet("\u{25a0}", "stopped"),
    }
}

/// An answer line for a question answered in Flashboard: `✓ allowed · answered in Flashboard`.
pub fn answered_elsewhere(line: &str, style: Style) -> String {
    let lk = Look::new(style);
    let (first, rest) = line.split_once('\n').map_or((line, None), |(a, b)| (a, Some(b)));
    let first = format!("{first}{}", lk.secondary(&format!(" \u{b7} {}", kael_turn::domain::open_ask::FROM_FLASHBOARD)));
    match rest {
        Some(rest) => format!("{first}\n{rest}"),
        None => first,
    }
}

/// The line for the model's questions answered in Flashboard: what was chosen, and where.
pub fn questions_answered_elsewhere(answers: &[kael_approval::domain::question::Answer], style: Style) -> String {
    use kael_approval::domain::question::Answer;
    let lk = Look::new(style);
    let said: Vec<String> = answers
        .iter()
        .map(|a| match a {
            Answer::Picked { labels, other } => labels.iter().cloned().chain(other.clone()).collect::<Vec<_>>().join(", "),
            Answer::Declined | Answer::NobodyThere | Answer::Cancelled => "skipped".to_string(),
            Answer::PickYourself => "the AI picks".to_string(),
        })
        .collect();
    format!("{} {}", lk.added("\u{2713}"), lk.secondary(&format!("{} \u{b7} {}", one_line(&said.join("; ")), kael_turn::domain::open_ask::FROM_FLASHBOARD)))
}

pub use kael_approval::domain::permission_request::{allowed_by_setting, auto_allowed, denied_without_asking, remembered_allowed};

/// One rule on the `/permissions` screen and where it comes from.
struct RuleRow<'a> {
    rule: String,
    /// Flush right: `this project`, or `you · read only`.
    from: &'a str,
    /// The detail's first line after the rule: where it is saved.
    saved: String,
}

/// The allowed rules, the project's first, then the person's own (read only).
fn rule_rows<'a>(l: &'a kael_approval::domain::listing::Listing, project_dir: &Path) -> Vec<RuleRow<'a>> {
    let project = relativize_paths(&l.local_path.display().to_string(), project_dir);
    let user = l.user_path.as_deref().map(|p| p.display().to_string());
    l.allow
        .iter()
        .map(|r| match l.new_rules.contains(r) {
            true => RuleRow { rule: one_line(r), from: NEW_IN_PROJECT, saved: format!("not in use until you say yes: in {project}") },
            false => RuleRow { rule: one_line(r), from: FROM_PROJECT, saved: format!("saved in {project}") },
        })
        .chain(l.user_allow.iter().map(|r| RuleRow {
            rule: one_line(r),
            from: "you \u{b7} read only",
            saved: user.as_deref().map_or_else(|| "your rules, read only".to_string(), |p| format!("saved in {p}, read only")),
        }))
        .collect()
}

/// Where a rule of this project's own file comes from; only these can be removed here.
const FROM_PROJECT: &str = "this project";
const NEW_IN_PROJECT: &str = "waits for your yes";

/// Which tools the rules bind, under each rule's detail.
const BINDS: [&str; 2] = ["for Claude, DeepSeek and OpenCode Go, run by Claude Code", "Codex, Gemini and Grok decide for themselves"];

/// `/permissions` to choose from on the full screen: the Allowed and Folders tabs, backspace removes
/// one of this project's rules (`/permissions remove <rule>`), `n` starts a new rule or
/// folder in the input box, and each rule's detail says where it is saved.
pub fn permissions_picker(l: &kael_approval::domain::listing::Listing, mode: &str, project_dir: &Path, lk: &Look) -> crate::render::picker::Picker {
    use crate::render::picker::{Binding, Choice, PickAction, PickKey, Picker};
    let rules = rule_rows(l, project_dir).into_iter().map(|r| {
        let detail = vec![format!("{}  {}", lk.ink(&r.rule), lk.secondary(&r.saved)), lk.secondary(BINDS[0]), lk.faint(BINDS[1])];
        let choice = Choice::new(r.rule.clone(), "", false).right(r.from).detail(detail);
        let removable = |choice: Choice| choice.on(PickKey::Backspace, PickAction::Run(format!("/permissions remove {}", r.rule)));
        if r.from == NEW_IN_PROJECT {
            removable(choice).on(PickKey::Enter, PickAction::Type(format!("/permissions allow {}", r.rule)))
        } else if r.from == FROM_PROJECT {
            removable(choice)
        } else {
            choice
        }
    });
    let folders = l.directories.iter().map(|d| {
        Choice::new(visible(d), "", false)
            .tab(1)
            .detail(vec![lk.secondary("the model may read and edit this folder too")])
            .on(PickKey::Backspace, PickAction::Run(format!("/permissions remove {d}")))
    });
    let waiting = l.waiting.iter().map(|w| {
        let choice = Choice::new(w.shown(), "", false).tab(1).right(waits(w)).detail(vec![lk.secondary(&w.shown()), lk.faint(&format!("not in use: {} asks for it", w.file))]);
        match &w.folder {
            Some(folder) if folder.to_str() == Some(w.shown().as_str()) => choice.on(PickKey::Enter, PickAction::Type(format!("/permissions dir {}", folder.display()))),
            _ => choice,
        }
    });
    Picker {
        title: "permissions".into(),
        right: if mode.is_empty() { String::new() } else { format!("mode {mode}") },
        tabs: vec!["Allowed".into(), "Folders".into()],
        choices: rules.chain(folders).chain(waiting).collect(),
        empty: "none yet: answer `a` at a question, or press n".into(),
        note: l.problems.iter().map(|p| format!("\u{2717} {}", one_line(p))).collect(),
        bindings: vec![
            Binding::hint(PickKey::Backspace, "remove").on_tab(0),
            Binding::does(PickKey::Char('n'), "new rule", PickAction::Type("/permissions allow ".into())).on_tab(0),
            Binding::hint(PickKey::Backspace, "remove").on_tab(1),
            Binding::does(PickKey::Char('n'), "add folder", PickAction::Type("/permissions dir ".into())).on_tab(1),
        ],
        enter: "add".into(),
        esc: "close".into(),
        ..Picker::default()
    }
}

/// Why no model gets a folder the project asks for.
fn waits(folder: &WaitingFolder) -> &'static str {
    if folder.folder.is_some() { "waits for your yes" } else { "not on this computer" }
}

/// A tab word: `Allowed 2`, in ink when it is the one shown, faint otherwise.
fn tab(name: &str, count: usize) -> String {
    format!("{name} {count}")
}

/// `left` then `right` flush right across `width`; `right` is left off when both do not fit.
fn spread(left: String, left_w: usize, right: &str, width: usize, lk: &Look) -> String {
    let rw = display_width(right);
    if right.is_empty() || left_w + 2 + rw > width {
        return truncate_to_width(&left, width);
    }
    format!("{left}{}{}", " ".repeat(width - left_w - rw), lk.faint(right))
}

/// The `/permissions` screen under a bright rule: the tabs as words (the allowed rules shown,
/// underlined in ink), each rule with where it comes from, the first rule's detail under a
/// dashed rule, the extra folders, problems, and the subcommands as keycaps.
pub fn permissions_text(l: &kael_approval::domain::listing::Listing, mode: &str, style: Style, width: usize, project_dir: &Path) -> String {
    let (lk, width) = (Look::new(style), clamp_width(width));
    let rows = rule_rows(l, project_dir);

    let right = if mode.is_empty() { String::new() } else { format!("mode {mode}") };
    let mut lines = vec![look::menu_top("permissions", &right, width, &lk), String::new()];
    let shown = tab("Allowed", rows.len());
    let mut tabs = lk.ink(&shown);
    let folders = l.directories.len() + l.waiting.len();
    if folders > 0 {
        tabs.push_str(&format!("   {}", lk.faint(&tab("Folders", folders))));
    }
    lines.push(truncate_to_width(&tabs, width));
    lines.push(lk.ink(&"\u{2500}".repeat(display_width(&shown).min(width))));

    if rows.is_empty() {
        let none = "none yet: answer `a` at a question, or use /permissions allow <rule> (e.g. /permissions allow Bash(cargo test:*))";
        lines.push(truncate_to_width(&format!("  {}", lk.faint(none)), width));
    }
    for (i, r) in rows.iter().enumerate() {
        let text = format!("{}{}", look::marker(i == 0), r.rule);
        let painted = if i == 0 { lk.strong(&text) } else { lk.secondary(&text) };
        lines.push(spread(painted, display_width(&text), r.from, width, &lk));
    }
    lines.push(look::dashed(width, &lk));
    if let Some(first) = rows.first() {
        lines.push(truncate_to_width(&format!("{}  {}", lk.ink(&first.rule), lk.secondary(&first.saved)), width));
    }
    lines.push(truncate_to_width(&lk.secondary(BINDS[0]), width));
    lines.push(truncate_to_width(&lk.faint(BINDS[1]), width));

    if !l.directories.is_empty() {
        lines.push(String::new());
        lines.push(look::section("folders", &l.directories.len().to_string(), width, &lk));
        lines.extend(l.directories.iter().map(|d| truncate_to_width(&format!("  {}", lk.secondary(&visible(d))), width)));
    }
    if !l.waiting.is_empty() {
        lines.push(String::new());
        lines.push(look::section("folders not in use", &l.waiting.len().to_string(), width, &lk));
        for w in &l.waiting {
            let gone = if w.folder.is_some() { "" } else { "not on this computer: " };
            lines.extend(wrap_hard(&format!("{gone}{}", w.shown()), width.saturating_sub(2)).into_iter().map(|row| format!("  {}", lk.secondary(&row))));
        }
        lines.push(truncate_to_width(&lk.faint("this project asks for these; add one with /permissions dir <folder>"), width));
    }
    if !l.problems.is_empty() {
        lines.push(String::new());
        lines.extend(l.problems.iter().map(|p| truncate_to_width(&format!("{} {}", lk.alert("\u{2717}"), lk.secondary(&one_line(p))), width)));
    }
    lines.push(String::new());
    let lead = "/permissions  ";
    let hints = look::keys(&[("allow", "new rule"), ("remove", "remove one"), ("dir", "add a folder")], width.saturating_sub(lead.len()), &lk);
    lines.push(format!("{}{hints}", lk.faint(lead)));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::test_facts::*;
    use crate::render::{command_names, command_usage, complete, help_text, strip_ansi, CompleteCtx, MIN_WIDTH};


    /// Lay out a question about `lines` with the defaults the tests share.
    fn ask(lines: &[&str], always: bool, style: Style, width: usize) -> Prompt {
        let lines: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
        let always = always.then_some("Bash(cargo test:*)");
        permission_prompt(&Question { tool: "Bash", notes: &[], lines: &lines, always, note: None, style, width })
    }

    fn many(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("echo line-{i}")).collect()
    }

    fn rows_of(p: &Prompt) -> Vec<&str> {
        p.text.lines().collect()
    }

    const CHOICES: &str = "[y] Allow once   [a] Always for Bash(cargo test:*)   [n] No";
    const KEYS: &str = "[esc] no   [ctrl c] stop the turn";

    #[test]
    fn the_question_is_shaped_like_the_full_screen_card() {
        let p = ask(&["cargo test --quiet"], true, OFF, 100);
        let rows = rows_of(&p);
        assert!(rows[0].starts_with("── ALLOW THIS COMMAND? ─"), "{rows:?}");
        assert_eq!(display_width(rows[0]), 99);
        assert_eq!(rows[1..], ["\u{2502} cargo test --quiet", CHOICES, KEYS]);
        assert_eq!(rows_of(&ask(&["x"], false, OFF, 100))[2], "[y] Allow once   [n] No");
        let edit = permission_prompt(&Question { tool: "Edit", notes: &[], lines: &["a.rs".to_string()], always: None, note: None, style: OFF, width: 60 });
        assert!(edit.text.starts_with("── ALLOW EDIT? ─"), "{}", edit.text);
        assert_eq!(approval_title("Bash", None), "allow this command?");
        assert_eq!(approval_title("Bash", Some(("w1", "codex"))), "w1 · codex asks");
    }

    #[test]
    fn the_lines_are_printed_exactly_as_given_never_rewritten() {
        let command = "rm -rf /proj/build /proj && cat /proj/.env";
        assert_eq!(rows_of(&ask(&[command], false, OFF, 100))[1], format!("\u{2502} {command}"));
        let content = ["/w/x.txt (20 bytes)".to_string(), "  path=/proj/src/a.rs".to_string()];
        let p = permission_prompt(&Question { tool: "Write", notes: &[], lines: &content, always: None, note: None, style: OFF, width: 100 });
        assert!(p.text.contains("\u{2502}   path=/proj/src/a.rs"), "{}", p.text);
    }

    #[test]
    fn a_command_that_does_not_fit_is_wrapped_never_cut() {
        let long = format!("echo {}", "x".repeat(300));
        for width in [40usize, 50, 60, 80, 120] {
            let p = ask(&[&long], true, OFF, width);
            for line in p.text.lines() {
                assert!(display_width(line) < width.max(MIN_WIDTH), "width {width}: {line:?}");
            }
            let flat: String = p.text.lines().collect();
            assert!(flat.contains("[y] Allow once") && flat.contains("[n] No") && flat.contains("Bash(cargo test:*)"), "every choice is whole at {width}: {}", p.text);
            assert!(!p.text.contains('\u{2026}'), "nothing is cut: {}", p.text);
            let kept: String = p.text.lines().filter_map(|l| l.strip_prefix("\u{2502} ").or_else(|| l.strip_prefix("\u{2506} "))).collect();
            assert_eq!(kept, long, "every character is on screen at width {width}");
            assert!(p.full.is_none(), "{width}");
        }
        assert_eq!(ask(&[&long], true, OFF, 100).text.lines().count(), 1 + 4 + 2);
    }

    #[test]
    fn every_line_of_a_multi_line_command_is_shown_with_a_gutter_and_a_continuation_mark() {
        let p = ask(&["echo hi", "rm -rf ~", &"y".repeat(60)], true, OFF, 40);
        let rows = rows_of(&p);
        assert!(rows[0].starts_with("── ALLOW THIS COMMAND?"), "{rows:?}");
        assert_eq!(rows[1], "\u{2502} echo hi");
        assert_eq!(rows[2], "\u{2502} rm -rf ~");
        assert!(rows[3].starts_with("\u{2502} y") && rows[4].starts_with("\u{2506} y"), "{rows:?}");
        assert_eq!(rows[rows.len() - 4..], ["[y] Allow once", "[a] Always for Bash(cargo test:*)", "[n] No", KEYS], "stacked when narrow");
    }

    #[test]
    fn a_long_input_is_kept_whole_for_the_pager_and_says_so_without_cutting_silently() {
        let lines = many(40);
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let p = ask(&refs, true, OFF, 80);
        let full = p.full.as_deref().expect("more than a screenful comes with the whole of it");
        for line in &lines {
            assert!(full.contains(line.as_str()), "{line}");
        }
        assert!(!full.contains("Allow once"), "the choices are not in the paged text");
        assert!(p.text.contains("more rows (40 lines in all): the pager above showed all of it"), "{}", p.text);
        assert!(p.text.lines().count() < 15 && p.text.contains("[y] Allow once") && !p.text.contains("line-30"), "{}", p.text);
        assert!(p.tail.contains("[y] Allow once") && !p.tail.contains("echo"), "{}", p.tail);
        let twenty = many(MAX_INLINE_ROWS);
        let refs: Vec<&str> = twenty.iter().map(String::as_str).collect();
        let p = ask(&refs, true, OFF, 80);
        assert!(p.full.is_none() && p.text.contains("line-20"), "{}", p.text);
    }

    #[test]
    fn options_of_the_call_are_printed_apart_from_the_input() {
        let lines = vec!["ls".to_string()];
        let notes = vec!["dangerouslyDisableSandbox=true".to_string()];
        let p = permission_prompt(&Question { tool: "Bash", notes: &notes, lines: &lines, always: None, note: None, style: OFF, width: 100 });
        assert_eq!(rows_of(&p)[1..3], ["options: dangerouslyDisableSandbox=true", "\u{2502} ls"]);
    }

    #[test]
    fn the_note_goes_under_the_choices_and_is_wrapped() {
        let lines = vec!["ls".to_string()];
        let note = "can't remember this one: it runs other commands and then some more words to make it long";
        let p = permission_prompt(&Question { tool: "Bash", notes: &[], lines: &lines, always: None, note: Some(note), style: OFF, width: 50 });
        let rows = rows_of(&p);
        assert_eq!(rows[2], "[y] Allow once   [n] No");
        assert!(rows.iter().all(|r| display_width(r) < 50), "{rows:?}");
        assert_eq!(rows[3..rows.len() - 1].concat(), note, "wrapped by columns, no character lost");
        assert_eq!(rows[rows.len() - 1], KEYS);
    }

    #[test]
    fn the_question_is_plain_text_and_painted_in_the_look_only_when_asked() {
        let lk = Look::new(ON);
        let p = ask(&["ls"], true, ON, 100);
        assert!(p.text.contains(&lk.decide("ALLOW THIS COMMAND?")), "the title is amber: {:?}", p.text);
        assert!(p.text.contains(&lk.keycap("y")) && p.text.contains(&lk.secondary("Allow once")), "{:?}", p.text);
        for hue in ["\x1b[36m", "\x1b[1mAllow"] {
            assert!(!p.text.contains(hue), "no old-look colour {hue:?}: {:?}", p.text);
        }
        let plain = ask(&["ls"], true, OFF, 100);
        assert_eq!(strip_ansi(&p.text).replace(" y ", "[y]").replace(" a ", "[a]").replace(" n ", "[n]").replace(" esc ", "[esc]").replace(" ctrl c ", "[ctrl c]"), plain.text);
        for text in [plain.text, ask(&["ls", "pwd"], true, OFF, 100).text, ask(&many(40).iter().map(String::as_str).collect::<Vec<_>>(), true, OFF, 80).full.unwrap_or_default()] {
            no_esc(&text);
        }
    }

    #[test]
    fn answered_questions_and_the_non_interactive_hint_read_plainly() {
        use kael_approval::domain::{always_plan::Always, settings_document::SettingsError};
        assert_eq!(permission_answered(&Settled::Allowed, OFF), "✓ allowed");
        let always = Always { rules: vec!["Bash(ls:*)".into()], folder: None };
        assert_eq!(permission_answered(&Settled::Remembered(always), OFF), "✓ allowed, and always in this project: Bash(ls:*)");
        let failed = permission_answered(&Settled::NotSaved(SettingsError("/p/.claude/settings.local.json: cannot write it".into())), OFF);
        assert_eq!(failed, "✓ allowed\n[permissions] /p/.claude/settings.local.json: cannot write it; allowed this once, nothing was saved");
        assert!(!failed.contains("always"), "{failed}");
        assert_eq!(permission_answered(&Settled::Denied("x".into()), OFF), "✗ denied");
        assert_eq!(permission_answered(&Settled::Stopped, OFF), "■ stopped");
        let hint = denied_without_asking("Bash");
        assert!(hint.starts_with("✗ denied Bash") && hint.contains("CODE_ALLOWED_TOOLS") && hint.contains("/permissions"), "{hint}");
    }

    fn listing() -> kael_approval::domain::listing::Listing {
        kael_approval::domain::listing::Listing {
            local_path: "/proj/.claude/settings.local.json".into(),
            waiting: Vec::new(),
            allow: vec!["Bash(cargo test:*)".into()],
            new_rules: vec![],
            directories: vec!["/opt/data".into()],
            user_path: Some("/home/u/.claude/settings.json".into()),
            user_allow: vec!["Bash(git status:*)".into()],
            problems: vec!["/x: not valid JSON".into()],
        }
    }

    #[test]
    fn the_permissions_screen_lists_rules_folders_user_rules_and_problems() {
        let text = permissions_text(&listing(), "edit", OFF, 60, Path::new("/proj"));
        let want = [
            "━━ PERMISSIONS ─────────────────────────────────── mode edit",
            "",
            "Allowed 2   Folders 1",
            "─────────",
            "▸ Bash(cargo test:*)                            this project",
            "  Bash(git status:*)                         you · read only",
            "┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄",
            "Bash(cargo test:*)  saved in .claude/settings.local.json",
            "for Claude, DeepSeek and OpenCode Go, run by Claude Code",
            "Codex, Gemini and Grok decide for themselves",
            "",
            "FOLDERS ────────────────────────────────────────────────── 1",
            "  /opt/data",
            "",
            "✗ /x: not valid JSON",
            "",
            "/permissions  [allow] new rule   [remove] remove one",
        ];
        assert_eq!(lines(&text), want, "{text}");
        for row in lines(&text) {
            assert!(display_width(row) <= 60, "{row:?}");
        }
        let l = listing();
        let empty = permissions_text(&kael_approval::domain::listing::Listing { allow: vec![], directories: vec![], user_allow: vec![], problems: vec![], ..l }, "edit", OFF, 60, Path::new("/proj"));
        assert!(empty.contains("Allowed 0") && empty.contains("none yet") && !empty.contains("Folders") && !empty.contains("read only"), "{empty}");
    }

    #[test]
    fn a_rule_that_waits_is_shown_as_not_in_use() {
        use crate::render::picker::{PickAction, PickKey};
        let rule = "Bash(cargo test:*)";
        let l = kael_approval::domain::listing::Listing { new_rules: vec![rule.into()], ..listing() };
        let text = permissions_text(&l, "edit", OFF, 72, Path::new("/proj"));
        assert!(text.contains("waits for your yes") && text.contains("not in use until you say yes: in") && !text.contains("saved in"), "{text}");
        let picker = permissions_picker(&l, "edit", Path::new("/proj"), &Look::new(OFF));
        assert_eq!(picker.choices[0].actions, [
            (PickKey::Backspace, PickAction::Run(format!("/permissions remove {rule}"))),
            (PickKey::Enter, PickAction::Type(format!("/permissions allow {rule}"))),
        ]);
    }

    #[test]
    fn folders_the_project_asks_for_are_shown_as_not_in_use() {
        use crate::render::picker::{PickAction, PickKey};
        let waits = |entry: &str, folder: Option<&str>| WaitingFolder { entry: entry.into(), folder: folder.map(Into::into), file: ".claude/settings.local.json" };
        let l = kael_approval::domain::listing::Listing { waiting: vec![waits("../lib", Some("/work/lib")), waits("/gone\u{7}", None), waits("x", Some("/work/a\nb"))], ..listing() };
        let text = permissions_text(&l, "edit", OFF, 72, Path::new("/proj"));
        assert!(text.contains("Folders 4"), "{text}");
        let row = |start: &str| lines(&text).into_iter().find(|row| row.starts_with(start)).unwrap_or_else(|| panic!("{start}: {text}")).to_string();
        assert!(row("FOLDERS NOT IN USE").ends_with(" 3") && row("FOLDERS ─").ends_with(" 1"));
        assert_eq!((row("  /work/lib"), row("  not on this").as_str()), ("  /work/lib".into(), "  not on this computer: /gone␇"));
        assert!(text.contains("add one with /permissions dir <folder>"));
        let long = WaitingFolder { folder: Some(format!("/work/{}/last", "x".repeat(100)).into()), ..l.waiting[0].clone() };
        let narrow = permissions_text(&kael_approval::domain::listing::Listing { waiting: vec![long], ..listing() }, "edit", OFF, 60, Path::new("/proj"));
        assert!(narrow.contains("/last") && lines(&narrow).iter().all(|row| display_width(row) <= 60), "all of a long path is shown: {narrow}");
        let picker = permissions_picker(&l, "edit", Path::new("/proj"), &Look::new(OFF));
        let does: Vec<_> = picker.choices.iter().filter(|c| c.tab == 1).map(|c| c.actions.first().cloned()).collect();
        assert_eq!(does, [
            Some((PickKey::Backspace, PickAction::Run("/permissions remove /opt/data".into()))),
            Some((PickKey::Enter, PickAction::Type("/permissions dir /work/lib".into()))),
            None,
            None,
        ]);
    }

    #[test]
    fn the_permissions_screen_is_width_safe_and_plain_without_colour() {
        for width in [20usize, 33, 80, 140] {
            let text = permissions_text(&listing(), "ask", OFF, width, Path::new("/proj"));
            no_esc(&text);
            for row in lines(&text) {
                assert!(display_width(row) <= width.max(MIN_WIDTH), "width {width}: {row:?}");
            }
        }
        let on = strip_ansi(&permissions_text(&listing(), "edit", ON, 80, Path::new("/proj")));
        let off = permissions_text(&listing(), "edit", OFF, 80, Path::new("/proj"));
        assert_eq!(on.lines().rev().skip(1).collect::<Vec<_>>(), off.lines().rev().skip(1).collect::<Vec<_>>());
    }

    #[test]
    fn answer_lines_are_quiet_and_marked() {
        let allowed = permission_answered(&Settled::Allowed, ON);
        assert_eq!(strip_ansi(&allowed), "✓ allowed");
        assert!(allowed.contains('\x1b') && !allowed.contains("\x1b[32m\u{2713} allowed"), "only the mark is coloured: {allowed:?}");
        assert_eq!(strip_ansi(&permission_answered(&Settled::Denied("x".into()), ON)), "✗ denied");
    }

    #[test]
    fn permissions_is_in_the_command_table_help_and_completion() {
        assert!(command_names().contains(&"/permissions"));
        assert!(help_text(OFF, 100).contains("/permissions"));
        assert_eq!(command_usage("/permissions").as_deref(), Some("/permissions [allow|remove|dir <x>]"));
        let c = complete("/permissions ", &CompleteCtx::default());
        assert_eq!(c.iter().map(|c| c.replacement.as_str()).collect::<Vec<_>>(), ["allow", "remove", "dir", "list"]);
    }
}
