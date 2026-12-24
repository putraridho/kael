//! A plan as text: how an agent is told where it stands, and how one without Kael's tool
//! writes it back, as a fenced `plan` block at the end of its answer.

use super::work_plan::{id_of, id_word, PlanRow, PlanStep, StepState, WorkPlan};

const FENCE: &str = "```";
/// The line that opens the block.
const OPEN: &str = "```plan";

fn mark(state: StepState) -> char {
    match state {
        StepState::Todo => ' ',
        StepState::Doing => '~',
        StepState::Done => 'x',
        StepState::Failed => '!',
        StepState::Skipped => '-',
    }
}

fn state_of(mark: &str) -> Option<StepState> {
    let mark = mark.to_ascii_lowercase();
    StepState::ALL.into_iter().find(|s| self::mark(*s).to_string() == mark)
}

/// The plan as an agent reads it: its title and count, then a line per step with its place,
/// which the person counts by, and its id.
pub fn for_agent(plan: &WorkPlan) -> String {
    if plan.is_empty() {
        return "The plan is empty.".to_string();
    }
    let title = if plan.title.is_empty() { String::new() } else { format!(" \"{}\"", plan.title) };
    let mut out = format!("Plan{title}, {}:", plan.tally());
    for (n, step) in plan.steps.iter().enumerate() {
        let worker = step.held_by().map(|w| format!(", worker {} {}", w.id, if w.ended { "ended, not merged" } else { "is on it" }));
        let words = if step.text_by_person { ", the user's words" } else { "" };
        out.push_str(&format!("\n{}. {} [{}{}{words}] {}", n + 1, id_word(step.id), step.state.word(), worker.unwrap_or_default(), step.text));
        if let Some(note) = &step.note {
            out.push_str(&format!(" ({note})"));
        }
    }
    out
}

/// A step in one line for the person: its text, why it failed or was skipped, and who has it.
pub fn with_notes(step: &PlanStep) -> String {
    let mut out = step.text.clone();
    if matches!(step.state, StepState::Failed | StepState::Skipped) {
        out.push_str(&format!(" · {}", step.state.word()));
        if let Some(note) = &step.note {
            out.push_str(&format!(": {note}"));
        }
    }
    if let Some(worker) = step.held_by() {
        out.push_str(&format!(" · {}{}", worker.id, if worker.ended { ", not merged yet" } else { "" }));
    }
    out
}

/// The plan as the block an agent writes it in.
pub fn as_block(plan: &WorkPlan) -> String {
    let rows = plan.steps.iter().map(|s| {
        let note = match &s.note {
            _ if !has_reason(s.state) => String::new(),
            Some(why) => format!(" | {}", why.replace('|', "/")),
            None if s.text.contains(" | ") => " |".to_string(),
            None => String::new(),
        };
        format!("- [{}] {} {}{note}\n", mark(s.state), id_word(s.id), s.text)
    });
    format!("{OPEN}\n{}{FENCE}", rows.collect::<String>())
}

/// Whether a row says why its step is in `state`.
fn has_reason(state: StepState) -> bool {
    matches!(state, StepState::Failed | StepState::Skipped)
}

/// `- [x] s3 text | why`, or `None` when the line is no such row. An id is written small, as Kael
/// writes it: `S3 bucket policy` is about a bucket.
fn row(line: &str) -> Option<PlanRow> {
    let rest = line.trim().strip_prefix(['-', '*', '+'])?.trim_start().strip_prefix('[')?;
    let (marked, rest) = rest.split_once(']')?;
    let state = state_of(marked)?;
    let rest = numbered(rest.trim()).1;
    let (rest, note) = match (rest.strip_suffix(" |"), rest.rsplit_once(" | ")) {
        _ if !has_reason(state) => (rest, None),
        (Some(text), _) => (text, None),
        (None, Some((text, note))) => (text, Some(note.trim().to_string())),
        (None, None) => (rest, None),
    };
    let whole = rest.trim();
    let (word, text) = whole.split_once(' ').unwrap_or((whole, ""));
    let id = Some(word.trim_matches(|c| ":.*()[]`".contains(c))).filter(|w| w.starts_with('s')).and_then(id_of);
    let dashed = |text: &str| text.starts_with(['-', '\u{2013}', '\u{2014}']) && text.chars().nth(1) == Some(' ');
    let text = match text.trim_start() {
        _ if id.is_none() => whole,
        text if dashed(text) => text.split_once(' ').map_or("", |(_, rest)| rest),
        text => text,
    };
    Some(PlanRow { id, text: text.trim().to_string(), whole: whole.to_string(), state, note })
}

/// The number in front of `3. text`, and the text.
fn numbered(text: &str) -> (Option<u32>, &str) {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = text[digits..].strip_prefix(['.', ')']).filter(|r| r.starts_with(' '));
    match (text[..digits].parse().ok(), after) {
        (Some(id), Some(rest)) => (Some(id), rest.trim_start()),
        _ => (None, text),
    }
}

/// `answer` without its plan blocks, and the rows of the last one.
pub fn take_block(answer: &str) -> (String, Vec<PlanRow>) {
    let mut filter = BlockFilter::default();
    let mut shown = filter.push(answer);
    shown.push_str(&filter.finish());
    let rows = std::mem::take(&mut filter.rows);
    (if shown == answer { shown } else { shown.trim_end().to_string() }, rows)
}

/// Takes the plan blocks out of an answer as it streams, so the list is not shown twice. Only a
/// whole block with a step in it is one: anything else is part of the answer, as is a block
/// inside another fence, and is given back. So are lines in the block that are no steps.
#[derive(Debug, Default)]
pub struct BlockFilter {
    /// The start of a line that may turn out to open a block, or the line inside one.
    held: String,
    /// What of the line was shown before it ended.
    begun: String,
    /// The lines of the block so far, as they came.
    block: Option<String>,
    /// The fence the answer has open, as it was written.
    fence: Option<String>,
    rows: Vec<PlanRow>,
}

impl BlockFilter {
    /// What of `text` to show now.
    pub fn push(&mut self, text: &str) -> String {
        let mut shown = String::new();
        for piece in text.split_inclusive('\n') {
            self.held.push_str(piece);
            if self.held.ends_with('\n') {
                shown.push_str(&self.end_line());
            } else if self.block.is_none() && (!self.begun.is_empty() || !may_open(&self.held)) {
                self.begun.push_str(&self.held);
                shown.push_str(&std::mem::take(&mut self.held));
            }
        }
        shown
    }

    /// The rest, once the answer has ended. A block without its end may lack steps too, so it
    /// changes nothing and is given back.
    pub fn finish(&mut self) -> String {
        let shown = self.end_line();
        format!("{shown}{}", self.block.take().unwrap_or_default())
    }

    /// The line has ended: what of it is still to show.
    fn end_line(&mut self) -> String {
        let (begun, rest) = (std::mem::take(&mut self.begun), std::mem::take(&mut self.held));
        if begun.is_empty() {
            return if rest.is_empty() { rest } else { self.line(rest) };
        }
        self.pass(format!("{begun}{rest}").trim());
        rest
    }

    /// Notes a line of the answer itself: it may open or close a fence.
    fn pass(&mut self, bare: &str) {
        match &self.fence {
            Some(open) if closes(bare, open) => self.fence = None,
            Some(_) => {}
            None => self.fence = fence_of(bare),
        }
    }

    fn line(&mut self, line: String) -> String {
        let bare = line.trim();
        if let Some(mut block) = self.block.take() {
            block.push_str(&line);
            if bare != FENCE {
                self.block = Some(block);
                return String::new();
            }
            let rows: Vec<PlanRow> = block.lines().filter_map(row).collect();
            if rows.is_empty() {
                return block;
            }
            self.rows = rows;
            let inside = block.lines().filter(|l| ![OPEN, FENCE, ""].contains(&l.trim()) && row(l).is_none());
            return inside.map(|l| format!("{l}\n")).collect();
        }
        if self.fence.is_none() && bare == OPEN {
            self.block = Some(line);
            return String::new();
        }
        self.pass(bare);
        line
    }
}

/// The fence `bare` opens: its run of backticks or tildes.
fn fence_of(bare: &str) -> Option<String> {
    let mark = bare.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run: String = bare.chars().take_while(|c| *c == mark).collect();
    let inline = mark == '`' && bare[run.len()..].contains('`');
    (run.len() >= FENCE.len() && !inline).then_some(run)
}

/// `answer`, which was stopped halfway, with the code block closed that it leaves open: what
/// comes after it in a file would be part of the block.
pub fn whole_markdown(answer: &str) -> String {
    let answer = answer.trim_end();
    let mut open: Option<String> = None;
    let (mut items, mut at) = (Vec::new(), 0);
    for line in answer.lines().filter(|line| !line.trim().is_empty()) {
        let indent = line.len() - line.trim_start().len();
        while items.pop_if(|text| indent < *text).is_some() {
            open = None;
        }
        let (mut from, mut bare) = (indent, line.trim());
        while let (None, Some(mark)) = (&open, item_mark(bare)) {
            from += mark;
            bare = bare[mark..].trim_end();
            items.push(from);
        }
        open = match open {
            Some(fence) if closes(bare, &fence) => None,
            None => fence_of(bare).inspect(|_| at = from),
            still => still,
        };
    }
    open.map_or_else(|| answer.to_string(), |fence| format!("{answer}\n{}{fence}", " ".repeat(at)))
}

/// How long the mark is that makes `bare` an item of a list, with the spaces after it.
fn item_mark(bare: &str) -> Option<usize> {
    let digits = bare.bytes().take_while(u8::is_ascii_digit).count();
    let marks: &[char] = if digits > 0 { &['.', ')'] } else { &['-', '*', '+'] };
    let text = bare[digits..].strip_prefix(marks)?;
    let spaces = text.len() - text.trim_start().len();
    (spaces > 0).then_some(digits + 1 + spaces)
}

fn closes(bare: &str, open: &str) -> bool {
    bare.starts_with(open) && bare.chars().all(|c| open.starts_with(c))
}

/// The unfinished line `held` may still become the line that opens a block.
fn may_open(held: &str) -> bool {
    let bare = held.trim_start();
    OPEN.starts_with(bare) || bare.trim_end() == OPEN
}

/// Whether a section with this heading says something about the plan, and not what to do:
/// `## Open questions`, but not the document's own title nor `## Add notes to the export`.
fn is_aside(heading: &str) -> bool {
    const ABOUT: [&str; 9] = ["risks", "questions", "alternatives", "assumptions", "non-goals", "limitations", "notes", "scope", "why"];
    let words: Vec<String> = heading.trim_start_matches('#').split_whitespace().map(str::to_lowercase).collect();
    let about = |w: &String| ABOUT.contains(&w.trim_matches(|c: char| !c.is_alphanumeric()));
    heading.starts_with("##") && (words.first().is_some_and(about) || words.len() <= 3 && words.iter().any(about))
}

/// The steps of a plan written as a document, and the document without them: its longest list
/// of numbered or checkbox lines, but for those under a heading like Risks. Nested lines under a step stay in the document.
pub fn steps_in(document: &str) -> (String, Vec<PlanRow>) {
    let lines: Vec<&str> = document.lines().collect();
    let step = |line: &str| -> Option<PlanRow> {
        if line.starts_with([' ', '\t']) {
            return None;
        }
        row(line).or_else(|| match numbered(line) {
            (Some(_), text) => Some(PlanRow { text: text.replace("**", ""), ..PlanRow::default() }),
            _ => None,
        })
    };
    let mut best: Vec<usize> = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    let (mut fenced, mut aside) = (false, false);
    for (n, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with(FENCE) {
            fenced = !fenced;
        }
        if !fenced && !aside && step(line).is_some() {
            run.push(n);
        } else if !fenced && line.starts_with('#') {
            run.clear();
            aside = is_aside(line);
        }
        if run.len() > best.len() {
            best.clone_from(&run);
        }
    }
    let plain_steps = best.windows(2).all(|w| w[1] == w[0] + 1);
    let rows = best.iter().filter_map(|n| step(lines[*n])).collect();
    if !plain_steps {
        return (document.to_string(), rows);
    }
    let rest: Vec<&str> = lines.iter().enumerate().filter(|(n, _)| !best.contains(n)).map(|(_, l)| *l).collect();
    (rest.join("\n").trim().to_string(), rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::work_plan::{AgentChange, PersonChange, SetStep};

    fn plan() -> WorkPlan {
        let mut plan = WorkPlan { title: "Split the parser".into(), ..WorkPlan::default() };
        plan.rewrite(&[
            PlanRow { text: "read it".into(), state: StepState::Done, ..PlanRow::default() },
            PlanRow { text: "move a | b".into(), state: StepState::Todo, ..PlanRow::default() },
            PlanRow { text: "test".into(), state: StepState::Failed, note: Some("no cargo".into()), ..PlanRow::default() },
        ]);
        plan
    }

    #[test]
    fn a_block_an_answer_leaves_open_is_closed_as_it_was_opened() {
        assert_eq!(whole_markdown("So:\n```rust\nfn a() {\n"), "So:\n```rust\nfn a() {\n```");
        assert_eq!(whole_markdown("- ```sh\n  ls"), "- ```sh\n  ls\n  ```");
        assert_eq!(whole_markdown("* 12) ```sh\n      ls\n"), "* 12) ```sh\n      ls\n      ```");
        assert_eq!(whole_markdown("1. a\n  ```\nls"), "1. a\n  ```\nls\n  ```", "beside the list, not in it");
        assert_eq!(whole_markdown("- a\n  - b\n\n  ```\n  ls"), "- a\n  - b\n\n  ```\n  ls\n  ```");
        assert_eq!(whole_markdown("```\n- a\nb"), "```\n- a\nb\n```", "a line of code, not an item");
        assert_eq!(whole_markdown("1. So:\n   ~~~~\n   ```\n   a\n   ~~~"), "1. So:\n   ~~~~\n   ```\n   a\n   ~~~\n   ~~~~");
        for whole in ["", "Done.", "```\na\n```\nDone.", "Use ```x``` here", "-```sh", "- ```sh\n  ls\n  ```\nDone.", "- a\n  - ```sh\n    ls\nleft the list", "**bold** text", "2026 was", "```\na\n````"] {
            assert_eq!(whole_markdown(whole), whole);
        }
    }

    #[test]
    fn a_plan_written_back_as_told_changes_nothing() {
        let kept = plan();
        let (shown, rows) = take_block(&format!("Here it is.\n\n{}\n", as_block(&kept)));
        assert_eq!(shown, "Here it is.");
        let mut again = kept.clone();
        again.rewrite(&rows);
        assert_eq!(again, kept);
    }

    #[test]
    fn the_agent_reads_who_has_a_step_and_whose_words_it_is() {
        let mut plan = plan();
        plan.give_to_worker(2, "w1-1");
        plan.change_by_person(&PersonChange::Edit { id: 1, text: "read all of it".into() }).unwrap();
        let text = for_agent(&plan);
        assert_eq!(text, "Plan, 1 of 3 done, 1 failed:\n1. s1 [done, the user's words] read all of it\n2. s2 [doing, worker w1-1 is on it] move a | b\n3. s3 [failed] test (no cargo)");
    }

    #[test]
    fn a_block_never_shows_while_it_streams() {
        let answer = "Done.\n```rust\nlet x = 1;\n```\n`` ok\n```plan\n- [x] s1 one\n```\nBye";
        let whole = take_block(answer);
        assert_eq!(whole.0, "Done.\n```rust\nlet x = 1;\n```\n`` ok\nBye");
        for size in 1..7 {
            let mut filter = BlockFilter::default();
            let chars: Vec<char> = answer.chars().collect();
            let mut shown: String = chars.chunks(size).map(|c| filter.push(&c.iter().collect::<String>())).collect();
            shown.push_str(&filter.finish());
            assert_eq!((shown.as_str(), filter.rows.clone()), (whole.0.as_str(), whole.1.clone()), "{size} at a time");
        }
    }

    #[test]
    fn a_block_cut_off_changes_nothing_and_is_not_lost() {
        let cut = "Hm\n```plan\n- [x] s1 one\n- [ ] s2 tw";
        assert_eq!(take_block(cut), (cut.to_string(), Vec::new()));
        let (shown, rows) = take_block("```plan\n- [ ] one\nWARNING: not on Friday\n```");
        assert_eq!((shown.as_str(), rows.len()), ("WARNING: not on Friday", 1));
    }

    #[test]
    fn a_plan_goes_back_and_forth_as_a_block_unchanged() {
        let mut plan = WorkPlan::default();
        for text in ["one", "two | b", "three", "four | c"] {
            plan.change_by_person(&PersonChange::Add { after: None, text: text.into() }).unwrap();
        }
        plan.change_by_agent(&AgentChange { set: vec![SetStep { id: 1, state: StepState::Doing, note: Some("half way".into()) }, SetStep { id: 4, state: StepState::Failed, note: Some("x | y |".replace('|', "/")) }], ..AgentChange::default() });
        plan.change_by_person(&PersonChange::Set { id: 2, state: StepState::Skipped }).unwrap();
        plan.give_to_worker(3, "w1");
        let kept = plan.clone();
        for _ in 0..2 {
            plan.rewrite(&take_block(&as_block(&plan)).1);
            assert_eq!(plan, kept);
        }
    }

    #[test]
    fn a_row_names_its_step_in_any_of_the_usual_ways() {
        let ids = |text: &str| row(&format!("- [x] {text}")).map(|r| (r.id, r.text));
        assert_eq!(ids("s1"), Some((Some(1), String::new())));
        assert_eq!(ids("s2: moved"), Some((Some(2), "moved".into())));
        assert_eq!(ids("2. s2 move"), Some((Some(2), "move".into())));
        for spelt in ["**s2** two", "s2. two", "(s2) two", "[s2] two", "`s2` two", "s2 - two"] {
            assert_eq!(ids(spelt), Some((Some(2), "two".into())), "{spelt}");
        }
        assert_eq!(ids("s2 --dry-run prints the files"), Some((Some(2), "--dry-run prints the files".into())));
        assert_eq!(ids("S3 bucket"), Some((None, "S3 bucket".into())));
        let mut plan = plan();
        plan.rewrite(&take_block("```plan\n- [x] s1\n- [x] s2: move it\n- [ ] s9 storage class\n- [!] s3 test | no cargo\n```").1);
        assert_eq!(plan.steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["read it", "move it", "s9 storage class", "test"]);
    }

    #[test]
    fn a_list_of_risks_is_no_plan() {
        let document = "## Steps\n1. one\n2. two\n## Risks\n1. a\n2. b\n3. c\n";
        assert_eq!(steps_in(document).1.len(), 2);
        assert_eq!(steps_in("## Open questions\n1. a?\n2. b?").1, []);
        assert_eq!(steps_in("## Steps\n1. one\n2. two\n## Risks and open questions\n1. a?\n2. b?\n3. c?").1[0].text, "one");
        for steps in ["# Add notes to the export", "# Fix the question dialog", "## Annotate what a note says", "```\n# note: slow\n```"] {
            assert_eq!(steps_in(&format!("{steps}\n1. one\n2. two")).1.len(), 2, "{steps}");
        }
    }

    #[test]
    fn the_steps_of_a_document_are_its_longest_list() {
        let document = "# Plan\n\nWhy we do it.\n\n1. **Read** the file\n2. Move the types\n3) Test\n\n## Risks\n\n1. None\n";
        let (rest, rows) = steps_in(document);
        assert_eq!(rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Read the file", "Move the types", "Test"]);
        assert_eq!(rest, "# Plan\n\nWhy we do it.\n\n\n## Risks\n\n1. None");
    }

    #[test]
    fn steps_with_details_leave_the_document_whole() {
        let document = "1. Read\n   - the file\n2. Move\n   ```\n1. not a step\n   ```\n";
        let (rest, rows) = steps_in(document);
        assert_eq!((rest.as_str(), rows.len()), (document, 2));
        assert_eq!(steps_in("Just words, 3. of them").1, []);
    }

    #[test]
    fn a_block_that_is_no_plan_stays_in_the_answer() {
        for answer in [
            "The format:\n```plan\n1. boil water\n```\nEnjoy.",
            "No end:\n```plan\n- [ ] one\n\nA warning: do not deploy.\nAnd more.",
            "A file:\n````markdown\n```plan\n- [ ] sample row\n```\n````\nEnd.",
            "```rust\nfn main() {}\n```",
        ] {
            assert_eq!(take_block(answer), (answer.to_string(), Vec::new()));
        }
    }

    #[test]
    fn a_big_s_is_a_word_and_no_id() {
        let row = row("- [ ] S3 bucket policy").unwrap();
        assert_eq!((row.id, row.text.as_str()), (None, "S3 bucket policy"));
    }
}
