//! Having an agent go on when it stopped at something auto mode did not give it.
//!
//! ACP answers a permission question with one of the agent's own options and has no room for a
//! reason, so the agent learns only "rejected". Antigravity then ends its turn, often with no
//! answer at all, and a run left alone would be over at its first refused command. So Kael keeps
//! what it refused and, when the prompt ends there, sends another one in the same session that says
//! what was refused, why, and to go on with the rest. A person's no ends the turn as it always
//! did: they are there to say what comes next. With nobody there each no is told, also one of a hook
//! or of plan mode.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::Value;

use super::permission::REMARKS;
use super::{rpc, Acp};
use crate::domain::event::of_call;
use crate::domain::left_out::{self, LeftOut, IN_A_ROW, IN_A_TURN, NOTHING_NEW, WENT_ON};
use crate::Event;

/// The request ids of the prompts after the first: above those of the setup.
const FIRST_FOLLOW_UP_ID: u64 = 100;

/// Shown as the result of a refused call of which the agent says no more.
const SKIPPED_ROW: &str = "skipped by auto mode";

/// What auto mode left out this turn, and what the agent did about it.
#[derive(Default)]
pub(super) struct Skips {
    /// Since the prompt that runs was sent.
    left_out: Vec<LeftOut>,
    /// What the last follow-up named, to name it again to an agent that says nothing even then.
    last_told: Vec<LeftOut>,
    /// What any follow-up named, what the agent's finished calls did, and how many follow-ups came
    /// after nothing that was new to either: an agent that looks around and then tries the same call
    /// again gets no further, and one that did another part of the task does.
    told: Vec<LeftOut>,
    done: HashSet<u64>,
    did_more: bool,
    nothing_new: u32,
    /// The calls that ended before the last follow-up: an agent that numbers its calls afresh in
    /// each prompt may use their ids again.
    over: HashSet<String>,
    /// The refused calls of the turn, by the agent's ids.
    refused: HashSet<String>,
    /// The calls that had begun when the last one was refused: one of these that ends later does
    /// not show that the agent went on.
    begun: HashSet<String>,
    /// Where the answer's text was at the last refusal.
    text_at: usize,
    /// The agent finished a call that it began after the last refusal.
    went_on: bool,
    /// The prompts sent since the agent last finished a call, and in this turn.
    in_a_row: u32,
    in_all: u32,
    /// A sub-agent was refused something: only it stopped, and the agent is not told why.
    in_a_sub_agent: bool,
    /// The line about the last follow-up, while it is open whether anything comes of it.
    pub(super) unsaid: Option<Event>,
}

impl Acp {
    pub(super) fn leave_out(&mut self, left_out: LeftOut, call: Option<&str>) {
        self.skips.left_out.push(left_out);
        self.skips.begun = self.calls.keys().cloned().collect();
        self.skips.refused.extend(call.map(String::from));
        self.skips.text_at = self.text.len();
        self.skips.went_on = false;
    }

    /// The same for what a sub-agent wanted.
    pub(super) fn leave_out_of_a_sub_agent(&mut self, left_out: LeftOut) {
        self.leave_out(left_out.of_a_sub_agent(), None);
        self.skips.in_a_sub_agent = true;
    }

    /// The agent finished `call`.
    pub(super) fn finished_a_call(&mut self, call: &str) {
        if !self.skips.refused.contains(call) && !self.skips.begun.contains(call) {
            self.skips.went_on = true;
            self.skips.in_a_row = 0;
            let did = self.calls.get(call).map(what_it_did);
            self.skips.did_more |= did.is_some_and(|did| self.skips.done.insert(did));
        }
    }

    /// Forget the call of an earlier prompt that had the id of one which begins now.
    pub(super) fn begins(&mut self, call: &str) {
        if self.skips.over.remove(call) {
            self.calls.remove(call);
            self.announced.remove(call);
            self.quiet_done.remove(call);
            self.skips.begun.remove(call);
            self.skips.refused.remove(call);
        }
    }

    /// Whether the agent said anything after the last refusal.
    pub(super) fn spoke_after_the_skip(&self) -> bool {
        !self.text.get(self.skips.text_at..).unwrap_or_default().trim().is_empty()
    }

    /// Whether the prompt that just ended with `stop` ended at something that was left out: no call
    /// of the agent's was finished after it, or nothing was said after it, or the agent broke off.
    /// One that was told to go on already has to say something.
    pub(super) fn stopped_at_a_skip(&self, stop: &str) -> bool {
        let broke_off = !self.spoke_after_the_skip() || stop != "end_turn";
        if self.skips.left_out.is_empty() { self.skips.in_all > 0 && broke_off } else { !self.skips.went_on || broke_off || self.skips.in_a_sub_agent }
    }

    /// Send the prompt that has the agent go on, if it stopped at a skip and there is a try left.
    /// `stop` is why it stopped: after a `refusal` an agent forgets the prompt that led there (ACP's
    /// stop reasons), so the task goes along again.
    pub(super) fn go_on(&mut self, stop: &str) -> Option<Event> {
        if !self.stopped_at_a_skip(stop) || self.skips.nothing_new >= NOTHING_NEW || self.skips.in_a_row >= IN_A_ROW || self.skips.in_all >= IN_A_TURN {
            return None;
        }
        let mut left_out: Vec<LeftOut> = Vec::new();
        for one in std::mem::take(&mut self.skips.left_out) {
            if !left_out.contains(&one) {
                left_out.push(one);
            }
        }
        self.skips.in_a_sub_agent = false;
        if std::mem::take(&mut self.skips.did_more) || left_out.iter().any(|one| !self.skips.told.contains(one)) {
            self.skips.nothing_new = 0;
        } else if !self.skips.told.is_empty() {
            self.skips.nothing_new += 1;
        }
        if !left_out.is_empty() {
            self.skips.told.extend_from_slice(&left_out);
            self.skips.last_told = left_out;
        }
        let mut text = left_out::go_on(&self.skips.last_told);
        if let Some(req) = self.request.as_ref().filter(|_| stop == "refusal") {
            text.push_str(&format!("\n\nThe task, in case it was lost:\n\n{}", req.prompt));
        }
        self.skips.in_a_row += 1;
        self.skips.in_all += 1;
        self.skips.went_on = false;
        if !self.text.trim().is_empty() && !self.text.ends_with("\n\n") {
            self.text.push_str("\n\n");
            self.piece_start = self.text.len();
        }
        self.skips.text_at = self.text.len();
        self.skips.over = self.calls.iter().filter(|(_, call)| ended(call)).map(|(id, _)| id.clone()).chain(self.skips.refused.iter().cloned()).collect();
        self.prompt_id = FIRST_FOLLOW_UP_ID + u64::from(self.skips.in_all);
        self.active = true;
        let prompt = serde_json::json!({"sessionId": self.session, "prompt": [{"type": "text", "text": text}]});
        self.outbound.push(rpc(self.prompt_id, "session/prompt", prompt));
        Some(Event::Hint(WENT_ON.into()))
    }

    /// The result of each refused call whose row still waits for one.
    pub(super) fn close_refused(&mut self) -> Vec<Event> {
        let refused = &self.skips.refused;
        let (closed, waiting): (Vec<String>, Vec<String>) = self.awaiting.drain(..).partition(|id| refused.contains(id) && !ended(&self.calls[id]));
        self.awaiting = waiting.into();
        closed.iter().flat_map(|id| of_call(Some(id), vec![Event::ToolResult { ok: false, text: SKIPPED_ROW.into(), exit: None }])).collect()
    }

    /// Whether `call` still runs at the end of a prompt. A refused one never ran, whatever the agent
    /// says of it.
    pub(super) fn still_runs(&self, id: &str, call: &Value) -> bool {
        call["kind"] == "execute" && call["status"] == "in_progress" && !self.skips.refused.contains(id)
    }
}

/// All that tells one call from another, so that an edit of a file is not the edit before it: what
/// it was given, without the agent's own remarks, and what it changes.
fn what_it_did(call: &Value) -> u64 {
    let mut hash = DefaultHasher::new();
    let tool = if call["name"].is_string() { &call["name"] } else { &call["title"] };
    tool.to_string().hash(&mut hash);
    match call["rawInput"].as_object() {
        Some(fields) => fields.iter().filter(|(field, _)| !REMARKS.contains(&field.as_str())).for_each(|(field, value)| (field, value.to_string()).hash(&mut hash)),
        None => call["rawInput"].to_string().hash(&mut hash),
    }
    call["content"].as_array().into_iter().flatten().filter(|part| part["type"] == "diff").for_each(|part| part.to_string().hash(&mut hash));
    hash.finish()
}

fn ended(call: &Value) -> bool {
    matches!(call["status"].as_str(), Some("completed" | "failed"))
}
