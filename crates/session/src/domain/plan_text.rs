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
        out.push_str(&format!("\n{}. {} [{}] {}", n + 1, id_word(step.id), step.state.word(), step.text));
        if let Some(note) = &step.note {
            out.push_str(&format!(" ({note})"));
        }
        if let Some(worker) = step.held_by() {
            let what = if worker.ended { "ended, not merged" } else { "is on it" };
            out.push_str(&format!(" (worker {} {what})", worker.id));
        }
        if step.text_by_person {
            out.push_str(" (the user's words)");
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
        let note = s.note.as_ref().map(|n| format!(" | {n}")).unwrap_or_default();
        format!("- [{}] {} {}{note}\n", mark(s.state), id_word(s.id), s.text)
    });
    format!("{OPEN}\n{}{FENCE}", rows.collect::<String>())
}

/// `- [x] s3 text | why`, or `None` when the line is no such row. An id is written small, as Kael
/// writes it: `S3 bucket policy` is about a bucket.
fn row(line: &str) -> Option<PlanRow> {
    let rest = line.trim().strip_prefix(['-', '*', '+'])?.trim_start().strip_prefix('[')?;
    let (marked, rest) = rest.split_once(']')?;
    let state = state_of(marked)?;
    let (id, text) = match rest.trim().split_once(' ') {
        Some((word, text)) if word.starts_with('s') && id_of(word).is_some() => (id_of(word), text),
        _ => (None, numbered(rest.trim()).1),
    };
    let (text, note) = match text.rsplit_once(" | ") {
        Some((text, note)) if matches!(state, StepState::Failed | StepState::Skipped) => (text, Some(note.trim().to_string())),
        _ => (text, None),
    };
    Some(PlanRow { id, text: text.trim().to_string(), state, note })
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
/// inside another fence, and is given back.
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

    /// The rest, once the answer has ended. A block that was cut off (the turn was stopped) says
    /// nothing; one that only lacks its end, with text after the steps, is given back.
    pub fn finish(&mut self) -> String {
        let shown = self.end_line();
        let block = self.block.take().unwrap_or_default();
        let lines: Vec<&str> = block.lines().skip(1).filter(|l| !l.trim().is_empty()).collect();
        let (last, steps) = lines.split_last().map_or(("", &lines[..]), |(last, steps)| (*last, steps));
        let cut_off = steps.iter().all(|l| row(l).is_some()) && (row(last).is_some() || last.trim_start().starts_with('-') || last.is_empty());
        if cut_off { shown } else { format!("{shown}{block}") }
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
            return String::new();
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

fn closes(bare: &str, open: &str) -> bool {
    bare.starts_with(open) && bare.chars().all(|c| open.starts_with(c))
}

/// The unfinished line `held` may still become the line that opens a block.
fn may_open(held: &str) -> bool {
    let bare = held.trim_start();
    OPEN.starts_with(bare) || bare.trim_end() == OPEN
}

/// The steps of a plan written as a document, and the document without them: its longest list
/// of numbered or checkbox lines. Nested lines under a step stay in the document.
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
    let mut fenced = false;
    for (n, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with(FENCE) {
            fenced = !fenced;
        }
        if !fenced && step(line).is_some() {
            run.push(n);
        } else if line.starts_with('#') {
            run.clear();
        }
        if run.len() > best.len() {
            best.clone_from(&run);
        }
    }
    let plain_steps = best.windows(2).all(|w| w[1] == w[0] + 1);
    let rows = best.iter().filter_map(|n| step(lines[*n])).map(|r| PlanRow { id: None, ..r }).collect();
    if !plain_steps {
        return (document.to_string(), rows);
    }
    let rest: Vec<&str> = lines.iter().enumerate().filter(|(n, _)| !best.contains(n)).map(|(_, l)| *l).collect();
    (rest.join("\n").trim().to_string(), rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::work_plan::PersonChange;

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
        assert_eq!(text, "Plan, 1 of 3 done, 1 failed:\n1. s1 [done] read all of it (the user's words)\n2. s2 [doing] move a | b (worker w1-1 is on it)\n3. s3 [failed] test (no cargo)");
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
    fn a_block_cut_off_says_nothing() {
        let (shown, rows) = take_block("Hm\n```plan\n- [x] s1 one\n- [ ] s2 tw");
        assert_eq!((shown.as_str(), rows.len()), ("Hm", 0));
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
