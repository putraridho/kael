//! The conversation as the router saw it: the turn log, which provider has seen how much
//! of it, and the CLI session each provider resumes.

use std::collections::{BTreeMap, HashMap};

use super::catch_up::{self, char_count, CHARS_PER_TOKEN};
use super::files_seen::FilesSeen;
use super::own_chat::OwnChat;
use super::session_name::{legacy_source, NameSource, NewName, SessionName};
use super::turn_record::{TurnRecord, TurnShown, INTERRUPTED_NOTE, ROLLBACK_NOTE, STOPPED_NOTE, UNDO_NOTE};
use kael_shared::ProviderId;

/// The conversation as the router saw it, plus what each provider's own CLI
/// session has lived through. `seen` is a prefix length into `log`: a provider has
/// seen `log[..seen]`. A prefix is enough because a provider that runs a turn is
/// (by the caller's contract) caught up first, so it never has holes.
#[derive(Debug, Clone, Default)]
pub struct Sessions {
    pub( crate) ids: HashMap<ProviderId, String>,
    pub( crate) seen: HashMap<ProviderId, usize>,
    pub( crate) log: Vec<TurnRecord>,
    /// What the session is called and where that came from (see [`SessionName`]).
    pub( crate) name: Option<SessionName>,
    /// The key of the conversation this session carries on, when it is not its own: a
    /// compacted conversation is a new session, and its workers still belong to it.
    pub( crate) carries_on: Option<String>,
    /// What showed that this conversation, or the one it carries on, had security work.
    pub( crate) security: Option<String>,
    /// The person heard that OpenCode Go is told of it. Not saved: a reopened conversation says it again.
    pub( crate) go_told: bool,
    /// Part of what this session carries on ran on an uncensored model.
    pub( crate) uncensored_before: bool,
    /// The files that the turns this session sums up had to do with, by the provider that ran them.
    pub( crate) files_before: BTreeMap<ProviderId, FilesSeen>,
    /// The person lets the chat go to AIs that a privacy rule limits although nobody can see which
    /// files a part of it read.
    pub(crate) unseen_allowed: bool,
    /// The name was changed here since the session was read or saved.
    pub( crate) renamed: bool,
    /// The provider's own chat this session shows, until that provider goes on in a copy of it.
    pub( crate) own_chat: Option<OwnChat>,
    /// The first turn that counts for how much context this session takes: those before it were
    /// read from an app, which keeps its chat small enough itself.
    pub( crate) counted_from: usize,
    /// The person only reads that chat: nothing was sent from here yet, so nothing is saved.
    pub( crate) only_read: bool }

/// Of a chat that was read from an app, at most this many characters count as context: a long one
/// has been compacted there, and what is copied fits the model that ran it.
const READ_CHARS: usize = 400_000;

/// The first turn of `log` that counts for its size (see [`READ_CHARS`]): the last one always does.
fn counted_from(log: &[TurnRecord]) -> usize {
    let mut chars = 0;
    let fits = |r: &&TurnRecord| {
        chars += record_chars(r);
        chars <= READ_CHARS
    };
    log.len() - log.iter().rev().take_while(fits).count().max(1).min(log.len())
}

fn record_chars(r: &TurnRecord) -> usize {
    char_count(&r.prompt) +
        char_count(&r.reply) +
        r.tools
            .iter()
            .map(|t| char_count(t))
            .sum::<usize>() }

impl Sessions {
    pub fn new() -> Self {
        Self::default()
    }

    /// The CLI session to resume for `p`, if it has one.
    pub fn session_id(&self, p: ProviderId) -> Option<&str> {
        self.ids.get(&p).map(String::as_str)
    }

    /// `p` has a conversation of its own for this session now. When that is the copy of the chat
    /// this one was opened from, no other copy is owed.
    pub fn set_session_id(&mut self, p: ProviderId, id: String) {
        self.own_chat.take_if(|chat| chat.provider == p);
        self.ids.insert(p, id);
    }

    /// The session that shows `chat`, whose turns are `log`: its provider has lived through them
    /// all, any other one is owed them, and it is not saved while the person only reads.
    pub fn reading(chat: OwnChat, log: Vec<TurnRecord>) -> Self {
        let seen = HashMap::from([(chat.provider, log.len())]);
        Self { seen, counted_from: counted_from(&log), log, own_chat: Some(chat), only_read: true, ..Self::default() }
    }

    /// The chat of its own app that `p` has to copy before it goes on with this session.
    pub fn own_chat_of(&self, p: ProviderId) -> Option<&OwnChat> {
        self.own_chat.as_ref().filter(|chat| chat.provider == p)
    }

    /// Whether this is a provider's own chat to which nothing was sent from here.
    pub fn is_only_read(&self) -> bool {
        self.only_read
    }

    /// The app whose chat this is while the person only reads it.
    pub fn reads_from(&self) -> Option<&'static str> {
        self.own_chat.as_ref().filter(|_| self.only_read).map(OwnChat::app)
    }

    /// No provider goes on in a conversation of its CLI: each is owed the whole log.
    fn forget_threads(&mut self) {
        self.ids.clear();
        self.seen.clear();
        self.own_chat = None;
    }

    /// Go on with `p` in a new conversation of its CLI, which is owed the whole log.
    pub fn start_anew(&mut self, p: ProviderId) {
        self.own_chat.take_if(|chat| chat.provider == p);
        self.ids.remove(&p);
        self.seen.remove(&p);
    }

    /// Append a turn. The provider that ran it lived it, so it is marked as having
    /// seen everything up to and including this turn. This relies on the caller
    /// having caught the provider up (see [`Sessions::mark_seen`]) before running it.
    pub fn record(&mut self, rec: TurnRecord) {
        let p = rec.provider;
        self.push(rec);
        self.mark_seen(p);
    }

    /// Every turn that was sent from here comes this way: from the first one on, the session is
    /// Kael's to save.
    fn push(&mut self, rec: TurnRecord) {
        self.only_read = false;
        self.log.push(rec);
    }

    /// Append a turn that got NO answer. Unlike [`Sessions::record`] this marks the
    /// provider caught up only if it already was before this turn: a provider that was
    /// still owed earlier turns when its attempt failed (login, stall, wrong folder)
    /// never read them, so it must get them next time. A provider that was current keeps
    /// its place (its own CLI session has seen the prompt), unless it was to copy a chat of its
    /// own app: the next attempt copies that again, and it does not have this turn.
    pub fn record_failed(&mut self, rec: TurnRecord) {
        let p = rec.provider;
        let was_current = self.missed_turns(p) == 0 && self.own_chat_of(p).is_none();
        self.push(rec);
        if was_current {
            self.mark_seen(p);
        }
    }

    /// Append a turn the user cancelled. Like [`Sessions::record_undo`] it marks NOBODY as
    /// caught up, not even `provider`, which ran it: that provider's own CLI session was
    /// killed mid-turn and never recorded it, so its next prompt carries the note too.
    /// `shown` keeps when it was asked, how long it ran and its steps, to show it again as it was.
    pub fn record_interrupted(&mut self, prompt: &str, provider: ProviderId, model: &str, tools: Vec<String>, shown: TurnShown) {
        self.push(TurnRecord {
            prompt: prompt.to_string(),
            provider,
            model: model.to_string(),
            reply: INTERRUPTED_NOTE.to_string(),
            tools,
            ok: false,
            shown,
        });
    }

    /// Append a message whose turn ended with Kael itself. Like [`Sessions::record_undo`] it marks nobody
    /// as caught up: which provider had it, and how far it came, is not known.
    pub fn record_stopped(&mut self, prompt: &str) {
        let (provider, model) = self.log.last().map_or((ProviderId::Claude, String::new()), |r| (r.provider, r.model.clone()));
        self.push(TurnRecord { prompt: prompt.into(), provider, model, reply: STOPPED_NOTE.into(), tools: Vec::new(), ok: false, shown: Default::default() });
    }

    /// Append a turn nobody has lived through (history brought from elsewhere): every
    /// provider is owed it, so the first prompt on any of them carries it.
    pub fn push_unseen(&mut self, rec: TurnRecord) {
        self.push(rec);
    }

    /// Declare `p` caught up with the whole log. Called after [`Sessions::catch_up`]
    /// has been put in front of a prompt.
    pub fn mark_seen(&mut self, p: ProviderId) {
        if self.own_chat_of(p).is_none() {
            self.seen.insert(p, self.log.len());
        }
    }

    /// How many logged turns `p`'s own session has not lived through.
    pub fn missed_turns(&self, p: ProviderId) -> usize {
        self.log.len().saturating_sub(self.seen.get(&p).copied().unwrap_or(0))
    }

    /// The catch-up block for `p`, or `None` when it missed nothing. Ends with
    /// `Now the user says:` so the caller can append the new prompt directly. It is
    /// shrunk step by step until it fits `budget_tokens` (see `catch_up`); if even
    /// the smallest form is over budget it is returned anyway, because losing a
    /// user prompt is worse than a few extra tokens.
    pub fn catch_up(&self, p: ProviderId, git_status: &str, budget_tokens: usize) -> Option<String> {
        self.catch_up_as(p, None, git_status, budget_tokens)
    }

    /// Like [`Sessions::catch_up`], but the header also names the receiving model
    /// (`You are: codex/gpt-6-luna`), so it can tell its own turns from the listed ones.
    pub fn catch_up_for(&self, p: ProviderId, model: &str, git_status: &str, budget_tokens: usize) -> Option<String> {
        self.catch_up_as(p, Some(model), git_status, budget_tokens)
    }

    fn catch_up_as(&self, p: ProviderId, model: Option<&str>, git_status: &str, budget_tokens: usize) -> Option<String> {
        let missed = &self.log[self.log.len() - self.missed_turns(p)..];
        if missed.is_empty() {
            return None;
        }
        Some(catch_up::build(missed, p, model, git_status, budget_tokens))
    }

    /// Every turn `p` missed, in full, or `None` when it missed nothing (see
    /// [`catch_up::with_full_text`]).
    pub fn missed_transcript(&self, p: ProviderId) -> Option<String> {
        let missed = &self.log[self.log.len() - self.missed_turns(p)..];
        (!missed.is_empty()).then(|| catch_up::full_transcript(missed))
    }

    /// The whole chat that `p` gets with the next prompt, in a copy or as text, when that is the one
    /// of its own app this session was opened from.
    pub fn own_chat_transcript(&self, p: ProviderId) -> Option<String> {
        self.own_chat_of(p).map(|_| catch_up::full_transcript(&self.log))
    }

    /// Rough token size of the whole dialogue at the built-in four characters per token.
    pub fn context_tokens_estimate(&self) -> usize {
        self.context_chars() / CHARS_PER_TOKEN
    }

    /// Characters of the whole dialogue (prompts, replies and tool rows), for estimating its
    /// size in a provider's own tokens.
    pub fn context_chars(&self) -> usize {
        self.log.iter().skip(self.counted_from).map(record_chars).sum()
    }

    /// Counts its turns as `other` does, which it has the first ones of.
    fn counted_as(mut self, other: &Self) -> Self {
        self.counted_from = if other.counts_all_turns() { 0 } else { counted_from(&self.log) };
        self
    }

    /// Whether every turn counts in [`Sessions::context_chars`].
    pub fn counts_all_turns(&self) -> bool {
        self.counted_from == 0
    }

    /// Characters of the turns `p`'s own session has not lived through: what a catch-up
    /// for it would be made from (before it is shrunk to its budget).
    pub fn missed_chars(&self, p: ProviderId) -> usize {
        self.log[self.log.len() - self.missed_turns(p)..].iter().map(record_chars)
            .sum()
    }

    /// The logged turns, oldest first (read-only: the session library searches them).
    pub fn log(&self) -> &[TurnRecord] {
        &self.log
    }

    /// Number of logged turns (answered, failed, interrupted, and undo notes).
    pub fn turns(&self) -> usize {
        self.log.len()
    }

    /// How many turns the person sees: a request that went on in another attempt is one.
    pub fn turns_shown(&self) -> usize {
        self.log.iter().filter(|r| r.moved().is_none()).count()
    }

    /// Every logged turn, oldest first (for `/replay`).
    pub fn records(&self) -> &[TurnRecord] {
        &self.log
    }

    /// The session's name, whichever stage it came from.
    pub fn name(&self) -> Option<&str> {
        self.name.as_ref().map(SessionName::text)
    }

    /// The name with where it came from, to give to a copy ([`Sessions::put_name`]).
    pub fn full_name(&self) -> Option<&SessionName> {
        self.name.as_ref()
    }

    /// Where the name came from, when there is one.
    pub fn name_source(&self) -> Option<NameSource> {
        self.name.as_ref().map(SessionName::source)
    }

    /// The person names the session (`None` takes the name away, so it is named automatically
    /// again). Whitespace is collapsed.
    pub fn set_name(&mut self, name: Option<&str>) {
        self.put_name(name.and_then(|n| SessionName::new(n, NameSource::Person)));
    }

    /// An automatic name from `source`, kept only if the current name yields to it (see
    /// [`SessionName::yields_to`]): a person's name is never replaced. True when it was taken.
    pub fn offer_name(&mut self, text: &str, source: NameSource) -> bool {
        let Some(offered) = SessionName::new(text, source) else { return false };
        if self.name.as_ref().is_some_and(|current| !current.yields_to(source)) {
            return false;
        }
        self.put_name(Some(offered));
        true
    }

    /// The name another holder of this conversation has.
    pub fn put_name(&mut self, name: Option<SessionName>) {
        self.name = name;
        self.renamed = true;
    }

    /// The session is saved under the name it has.
    pub fn name_saved(&mut self) {
        self.renamed = false;
    }

    /// A name a model wrote because the person asked for one while the session was called `was`.
    /// It takes the place of any name but one they gave it since.
    pub fn take_asked_name(&mut self, text: &str, was: Option<&SessionName>) -> NewName {
        if self.name_source() == Some(NameSource::Person) && self.full_name() != was {
            return NewName::NamedMeanwhile;
        }
        let had = self.name().or(was.map(SessionName::text)).map(String::from);
        if had.as_deref() == Some(text) {
            self.offer_name(text, NameSource::Generated);
            return NewName::Same;
        }
        self.put_name(SessionName::new(text, NameSource::Generated));
        NewName::Taken { was: had }
    }

    /// A name as it was saved, with its source. A name saved before sources were kept gets the
    /// source [`legacy_source`] reads from it. Call after the log is restored.
    pub fn restore_name(&mut self, text: Option<&str>, source: Option<NameSource>) {
        let first = self.log.first().map(|r| r.prompt.clone());
        self.name = text.and_then(|t| SessionName::new(t, source.unwrap_or_else(|| legacy_source(t, first.as_deref()))));
    }

    /// Whether the session still wants a model-written name: it has an answered turn and its
    /// name is missing or only the provisional one. A chat that is only read is sent
    /// to no model unless the person asks for a name.
    pub fn wants_generated_name(&self) -> bool {
        !self.only_read && self.last_answered().is_some() && self.name.as_ref().is_none_or(|n| n.yields_to(NameSource::Generated))
    }

    /// What the session is called in a list: its name, else what the person first asked.
    pub fn title(&self) -> Option<String> {
        self.name().map(String::from).or_else(|| self.first_prompt())
    }

    /// The first answered exchange: what the session is named after.
    pub fn first_exchange(&self) -> Option<(&str, &str)> {
        self.log.iter().find(|r| r.ok && !r.is_call_back() && !r.reply.trim().is_empty()).map(|r| (r.prompt.as_str(), r.reply.as_str()))
    }

    /// What the person first asked, one line: the name of the session in a list.
    pub fn first_prompt(&self) -> Option<String> {
        self.log.iter().filter(|r| !r.is_call_back()).map(|r| r.prompt.trim()).find(|p| !p.is_empty()).map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    /// Providers that ran a turn, in the order they first appeared.
    pub fn providers_used(&self) -> Vec<ProviderId> {
        let mut out: Vec<ProviderId> = Vec::new();
        for r in &self.log {
            if !out.contains(&r.provider) {
                out.push(r.provider);
            }
        }
        out
    }

    /// Whether part of the conversation ran on an uncensored model, also before `/compact`.
    pub fn ran_uncensored(&self) -> bool {
        self.uncensored_before || self.providers_used().iter().any(|p| p.is_uncensored_host())
    }

    /// The prompt and reply of the last turn that was answered, for Jev's correction question.
    pub fn last_answered(&self) -> Option<(&str, &str)> {
        self.log.iter().rev().find(|r| r.ok).map(|r| (r.prompt.as_str(), r.reply.as_str()))
    }

    /// Note that the user undid the changes of the previous turn. Unlike
    /// [`Sessions::record_failed`] this marks nobody as caught up, not even the provider
    /// that ran the turn: its own CLI session still believes the files are as it left
    /// them, so its next prompt carries this note and tells it to look again.
    pub fn record_undo(&mut self) {
        let (provider, model) = self.log.last().map_or((ProviderId::Claude, String::new()), |r| (r.provider, r.model.clone()));
        self.log.push(TurnRecord {
            prompt: "/undo".into(),
            provider,
            model,
            reply: UNDO_NOTE.into(),
            tools: Vec::new(),
            ok: false,
            shown: Default::default(),
        });
    }

    /// Files were rolled back from outside. Every CLI session still believes in its edits,
    /// so all are forgotten: the next prompt on any provider starts a fresh one that is
    /// given the conversation and this note.
    pub fn record_rollback(&mut self, files: &[String]) {
        let (provider, model) = self.log.last().map_or((ProviderId::Claude, String::new()), |r| (r.provider, r.model.clone()));
        self.forget_threads();
        self.log.push(TurnRecord {
            prompt: "(rollback)".into(),
            provider,
            model,
            reply: format!("{ROLLBACK_NOTE}: {}", files.join(", ")),
            tools: Vec::new(),
            ok: false,
            shown: Default::default(),
        });
    }

    /// Goes back to just before logged turn `len`: the later turns leave the log and are
    /// returned. Every CLI session lived through them, so all are forgotten: the next prompt
    /// on any provider starts a fresh one and is given the turns that are left.
    pub fn rewind_to(&mut self, len: usize) -> Vec<TurnRecord> {
        let left = self.log.split_off(len.min(self.log.len()));
        self.forget_threads();
        self.counted_from = if self.counts_all_turns() { 0 } else { counted_from(&self.log) };
        left
    }

    /// A new conversation with the logged turns before `len` and no CLI session: every
    /// provider is owed those turns (a fork).
    pub fn forked(&self, len: usize) -> Self {
        Self { log: self.log.iter().take(len).cloned().collect(), uncensored_before: self.uncensored_before, files_before: self.files_before.clone(), unseen_allowed: self.unseen_allowed, ..Self::default() }.counted_as(self).with_security_of(self)
    }

    /// Takes back the note [`Sessions::record_undo`] left, while it is still the last turn
    /// (the undo was redone). True when it was there.
    pub fn take_back_undo(&mut self) -> bool {
        let undo = self.log.last().is_some_and(|r| r.reply == UNDO_NOTE);
        if undo {
            self.log.pop();
        }
        undo
    }

    /// Forget everything (`/new`): sessions, what was seen, and the log.
    /// The conversation carries on in another folder: the providers' own CLI sessions belong
    /// to the old one, so they are forgotten, and every provider is owed the whole log.
    pub fn moved(&mut self) {
        self.forget_threads();
    }

    /// The conversation this session carries on, when it is not its own (`/compact`).
    pub fn carries_on(&self) -> Option<&str> {
        self.carries_on.as_deref()
    }

    pub fn carry_on(&mut self, conversation: String) {
        self.carries_on = Some(conversation);
    }

    /// What showed that the conversation had security work, when it had some.
    pub fn security(&self) -> Option<&str> {
        self.security.as_deref()
    }

    pub fn had_security(&mut self, how: String) {
        (self.security, self.go_told) = (Some(how), false);
    }

    /// Has what `other`, which this session carries on or sums up, knows of security work.
    pub fn with_security_of(mut self, other: &Self) -> Self {
        (self.security, self.go_told) = (other.security.clone(), other.go_told);
        self
    }

    /// Whether the person still has to hear that OpenCode Go is told of it; once.
    pub fn go_untold(&mut self) -> bool {
        !std::mem::replace(&mut self.go_told, true)
    }

    /// Start over with nothing but a summary of what was said (`/compact`), as part of the same
    /// `conversation`.
    pub fn compacted(&self, conversation: Option<String>) -> Self {
        Self { carries_on: conversation, uncensored_before: self.ran_uncensored(), ..Self::default() }.with_security_of(self).with_files_of(self)
    }

    /// The files that the conversation had to do with, by the provider that ran the turn. Empty for
    /// a turn that Kael ran.
    pub fn files(&self) -> BTreeMap<ProviderId, FilesSeen> {
        let mut all: BTreeMap<ProviderId, FilesSeen> = BTreeMap::new();
        self.files_of_turns().for_each(|(provider, files)| all.entry(provider).or_default().extend(files));
        all
    }

    /// [`Sessions::files`], each as it was kept.
    pub fn files_of_turns(&self) -> impl Iterator<Item = (ProviderId, &FilesSeen)> {
        let before = self.files_before.iter().map(|(provider, files)| (*provider, files));
        before.chain(self.log.iter().map(|turn| (turn.provider, &turn.shown.files))).filter(|(_, files)| !files.is_empty())
    }

    /// `provider` has what `files` names too, beside what the turns say.
    pub fn also_had(&mut self, provider: ProviderId, files: &FilesSeen) {
        let mut more = files.clone();
        more.without(&self.files().remove(&provider).unwrap_or_default());
        if !more.is_empty() {
            self.files_before.entry(provider).or_default().extend(&more);
        }
    }

    /// The session goes to another project: a rule on a whole path still covers the files of the
    /// one that it was in.
    pub fn keep_where_its_files_were(&mut self, project: &str) {
        self.files_before.values_mut().chain(self.log.iter_mut().map(|turn| &mut turn.shown.files)).for_each(|files| files.also_from(project));
    }

    /// For a copy that someone else can get: what this person allowed is not what they did.
    pub fn for_someone_else(mut self) -> Self {
        self.files_before.values_mut().chain(self.log.iter_mut().map(|turn| &mut turn.shown.files)).for_each(FilesSeen::leave_out_words);
        self.unseen_allowed = false;
        self
    }

    /// Whether nobody can see which files a part of the conversation read.
    pub fn has_unseen_files(&self) -> bool {
        self.files_of_turns().any(|(_, files)| files.unseen_by().is_some())
    }

    pub fn unseen_allowed(&self) -> bool {
        self.unseen_allowed
    }

    pub fn allow_unseen(&mut self, is_allowed: bool) {
        self.unseen_allowed = is_allowed;
    }

    /// Has what `other` had to do with, which this session sums up.
    pub fn with_files_of(mut self, other: &Self) -> Self {
        self.files_before = other.files();
        self.unseen_allowed = other.unseen_allowed;
        self
    }

    /// Whether `p` gets something of the conversation with its next prompt: turns it has not lived
    /// through, or what the first prompt sums up.
    pub fn is_to_be_told(&self, p: ProviderId) -> bool {
        self.missed_turns(p) > 0 || self.session_id(p).is_none()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The last `max_turns` turns as `user: ...\nassistant: ...` pairs, newest last,
    /// with replies cut to `reply_chars`. Short context for cheap classifiers that
    /// must tell what a short follow-up like "do it" refers to.
    pub fn recent_context(&self, max_turns: usize, reply_chars: usize) -> String {
        let start = self.log.len().saturating_sub(max_turns);
        self.log[start..]
            .iter()
            .map(|r| {
                let asked = if r.is_call_back() { "(workers finished)" } else { r.prompt.as_str() };
                format!("user: {asked}\nassistant: {}", r.reply.chars().take(reply_chars).collect::<String>())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    fn rec(provider: ProviderId, prompt: &str, reply: &str, tools: &[&str], ok: bool) -> TurnRecord {
        TurnRecord {
            prompt: prompt.into(),
            provider,
            model: "m1".into(),
            reply: reply.into(),
            tools: tools.iter().map(|t| t.to_string()).collect(),
            ok,
            shown: Default::default(),
        }
    }

    #[test]
    fn provider_that_ran_the_turn_never_misses_it() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "one", "r1", &[], true));
        s.record(rec(ProviderId::Codex, "two", "r2", &[], true));
        assert_eq!(s.missed_turns(ProviderId::Codex), 0);
        assert_eq!(s.missed_turns(ProviderId::Claude), 1);
        assert_eq!(s.missed_turns(ProviderId::Gemini), 2);
    }

    #[test]
    fn mark_seen_clears_missed_until_the_next_foreign_turn() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "one", "r1", &[], true));
        assert_eq!(s.missed_turns(ProviderId::Codex), 1);
        s.mark_seen(ProviderId::Codex);
        assert_eq!(s.missed_turns(ProviderId::Codex), 0);
        assert_eq!(s.catch_up(ProviderId::Codex, "", 1000), None);
        s.record(rec(ProviderId::Claude, "two", "r2", &[], true));
        let text = s.catch_up(ProviderId::Codex, "", 1000).unwrap();
        assert!(text.contains("two") && !text.contains("user: one"));
        assert!(text.contains("[turn 1 of 1"));
    }

    #[test]
    fn reset_forgets_everything() {
        let mut s = Sessions::new();
        s.set_session_id(ProviderId::Claude, "abc".into());
        s.record(rec(ProviderId::Claude, "p", "r", &[], true));
        assert_eq!(s.session_id(ProviderId::Claude), Some("abc"));
        s.reset();
        assert_eq!(s.session_id(ProviderId::Claude), None);
        assert_eq!(s.missed_turns(ProviderId::Codex), 0);
        assert_eq!(s.context_tokens_estimate(), 0);
        assert_eq!(s.recent_context(3, 100), "");
    }

    #[test]
    fn a_moved_conversation_keeps_its_turns_and_owes_every_provider_all_of_them() {
        let mut s = Sessions::new();
        s.set_session_id(ProviderId::Claude, "abc".into());
        s.record(rec(ProviderId::Claude, "one", "r1", &[], true));
        s.record(rec(ProviderId::Claude, "two", "r2", &[], true));
        s.moved();
        assert_eq!(s.session_id(ProviderId::Claude), None);
        assert_eq!(s.turns(), 2);
        assert_eq!(s.missed_turns(ProviderId::Claude), 2);
        assert!(s.catch_up(ProviderId::Claude, "", 1000).is_some_and(|text| text.contains("one") && text.contains("two")));
    }

    #[test]
    fn context_estimate_is_chars_over_four() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, &"a".repeat(40), &"b".repeat(60), &["Edit x"], true));
        assert_eq!(s.context_tokens_estimate(), (40 + 60 + 6) / 4);
    }

    #[test]
    fn recent_context_format_newest_last_and_truncated() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "q1", "a1", &[], true));
        s.record(rec(ProviderId::Codex, "q2", "abcdefgh", &[], true));
        s.record(rec(ProviderId::Claude, "q3", "a3", &[], true));
        assert_eq!(s.recent_context(2, 4), "user: q2\nassistant: abcd\nuser: q3\nassistant: a3");
        assert_eq!(s.recent_context(10, 100).matches("user: ").count(), 3);
    }

    #[test]
    fn a_failed_turn_keeps_a_provider_that_was_behind_owed_its_catch_up() {
        let rec = |p, ok: bool| TurnRecord { prompt: "q".into(), provider: p, model: "m".into(), reply: "r".into(), tools: vec![], ok, shown: Default::default() };
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, true));
        s.record(rec(ProviderId::Claude, true));
        s.record_failed(rec(ProviderId::Codex, false));
        assert_eq!(s.missed_turns(ProviderId::Codex), 3);
        s.mark_seen(ProviderId::Claude);
        s.record_failed(rec(ProviderId::Claude, false));
        assert_eq!(s.missed_turns(ProviderId::Claude), 0);
    }

    #[test]
    fn an_undo_is_told_to_every_provider_including_the_one_that_ran_the_turn() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "change it", "done", &["Edit a.rs"], true));
        assert_eq!(s.missed_turns(ProviderId::Claude), 0);
        s.record_undo();
        assert_eq!(s.missed_turns(ProviderId::Claude), 1);
        let text = s.catch_up(ProviderId::Claude, "", 1000).unwrap();
        assert!(text.contains("the user undid the changes of the previous turn"), "{text}");
        assert!(text.contains("FAILED"));
        assert_eq!(s.last_answered(), Some(("change it", "done")), "an undo note is not an answer");
    }

    fn opened() -> Sessions {
        let chat = OwnChat { provider: ProviderId::Codex, thread: "t-1".into(), path: "/c/t-1.jsonl".into(), turns: 2 };
        Sessions::reading(chat, vec![rec(ProviderId::Codex, "one", "a", &[], true), rec(ProviderId::Codex, "two", "b", &[], true)])
    }

    #[test]
    fn a_chat_that_is_only_read_owes_its_provider_a_copy_and_the_others_its_turns() {
        let s = opened();
        assert!(s.is_only_read());
        assert_eq!(s.own_chat_of(ProviderId::Codex).map(|c| c.thread.as_str()), Some("t-1"));
        assert_eq!((s.missed_turns(ProviderId::Codex), s.missed_turns(ProviderId::Claude)), (0, 2));
        assert_eq!(s.session_id(ProviderId::Codex), None, "the original is never gone on with");
        assert!(s.own_chat_of(ProviderId::Claude).is_none());
    }

    #[test]
    fn the_first_answer_makes_the_session_kaels_and_the_copy_is_made_once() {
        let mut s = opened();
        s.set_session_id(ProviderId::Codex, "copy".into());
        s.record(rec(ProviderId::Codex, "three", "c", &[], true));
        assert!(!s.is_only_read() && s.own_chat_of(ProviderId::Codex).is_none());
        assert_eq!((s.session_id(ProviderId::Codex), s.missed_turns(ProviderId::Codex)), (Some("copy"), 0));
    }

    #[test]
    fn a_copy_stays_owed_while_other_providers_answer_or_its_own_fails() {
        let mut s = opened();
        s.record_failed(rec(ProviderId::Codex, "three", "", &[], false));
        assert!(!s.is_only_read(), "a message was sent");
        assert_eq!(s.missed_turns(ProviderId::Codex), 1, "the copy is made of the original, which has no third turn");
        s.record(rec(ProviderId::Claude, "three", "c", &[], true));
        assert!(s.own_chat_of(ProviderId::Codex).is_some());
        assert_eq!((s.missed_turns(ProviderId::Codex), s.missed_turns(ProviderId::Claude)), (2, 0));
        s.start_anew(ProviderId::Codex);
        assert!(s.own_chat_of(ProviderId::Codex).is_none());
        assert_eq!(s.missed_turns(ProviderId::Codex), 4, "without a copy it is owed everything");
    }

    #[test]
    fn going_back_to_an_earlier_turn_gives_up_the_copy() {
        let mut s = opened();
        s.rewind_to(1);
        assert!(s.own_chat_of(ProviderId::Codex).is_none() && s.is_only_read());
        assert_eq!(s.missed_turns(ProviderId::Codex), 1);
        s.push_unseen(rec(ProviderId::Codex, "moved on", "", &[], false));
        assert!(!s.is_only_read(), "a message that another model took over was sent too");
    }

    #[test]
    fn a_long_chat_counts_its_last_turns_wherever_it_ends() {
        let long = |chars: usize| rec(ProviderId::Codex, &"y".repeat(chars), "", &[], true);
        let read = |log| Sessions::reading(OwnChat { provider: ProviderId::Codex, thread: "t-1".into(), path: "/c/t-1.jsonl".into(), turns: 2 }, log);
        assert!(read(vec![long(10), long(READ_CHARS + 1)]).context_chars() > READ_CHARS, "the last turn always counts");
        let mut s = read(vec![long(READ_CHARS / 4); 40]);
        let whole = s.context_chars();
        assert!(whole > READ_CHARS / 2 && s.forked(5).context_chars() == whole);
        s.rewind_to(5);
        assert_eq!(s.context_chars(), whole);
    }

    #[test]
    fn a_chat_that_went_on_in_its_app_is_not_as_it_was_opened() {
        let s = opened();
        let chat = s.own_chat_of(ProviderId::Codex).unwrap();
        let mut now = s.log().to_vec();
        assert!(chat.is_as_opened(s.log(), &now));
        now[1].reply = "b, and more".into();
        assert!(!chat.is_as_opened(s.log(), &now), "its last answer was still being written");
        now[1].reply = "b".into();
        now.push(rec(ProviderId::Codex, "three", "c", &[], true));
        assert!(!chat.is_as_opened(s.log(), &now));
    }

    #[test]
    fn rewinding_drops_the_later_turns_and_every_cli_session() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "one", "a", &[], true));
        s.set_session_id(ProviderId::Claude, "cli-1".into());
        s.record(rec(ProviderId::Codex, "two", "b", &[], true));
        s.record(rec(ProviderId::Claude, "three", "c", &[], true));
        let left = s.rewind_to(1);
        assert_eq!(left.iter().map(|r| r.prompt.as_str()).collect::<Vec<_>>(), ["two", "three"]);
        assert_eq!(s.turns(), 1);
        assert_eq!(s.session_id(ProviderId::Claude), None);
        assert_eq!(s.missed_turns(ProviderId::Claude), 1, "a fresh session is given what is left");
    }

    #[test]
    fn a_fork_keeps_the_turns_before_and_no_cli_session() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "one", "a", &[], true));
        s.record(rec(ProviderId::Claude, "two", "b", &[], true));
        s.set_name(Some("work"));
        s.had_security("a word".into());
        let fork = s.forked(1);
        assert_eq!(fork.security(), Some("a word"), "what is left out of the log is still what it carries on");
        assert_eq!((fork.turns(), fork.name(), fork.missed_turns(ProviderId::Claude)), (1, None, 1));
        assert_eq!(s.turns(), 2, "the source keeps its turns");
    }

    #[test]
    fn every_session_is_named_automatically_until_the_person_names_it() {
        use super::super::session_name::NameSource;
        let mut s = Sessions::new();
        assert!(!s.wants_generated_name(), "nothing answered yet");
        assert!(s.offer_name("Fix it", NameSource::FirstMessage));
        s.record(rec(ProviderId::Claude, "fix it", "done", &[], true));
        assert_eq!(s.first_exchange(), Some(("fix it", "done")));
        assert!(s.wants_generated_name());
        assert!(s.offer_name("Parser fix", NameSource::Generated));
        assert!(!s.wants_generated_name());
        assert!(!s.offer_name("Other", NameSource::FirstMessage), "an earlier stage never replaces a later one");
        s.set_name(Some("mine"));
        assert!(!s.offer_name("Generated again", NameSource::Generated), "the person's name is kept");
        assert_eq!((s.name(), s.name_source()), (Some("mine"), Some(NameSource::Person)));
        s.set_name(None);
        assert!(s.wants_generated_name(), "taking the name away lets it be named again");
    }

    #[test]
    fn a_session_with_no_answer_yet_is_not_named_by_a_model() {
        let mut s = Sessions::new();
        s.record_failed(rec(ProviderId::Claude, "fix it", "", &[], false));
        assert!(!s.wants_generated_name());
        assert_eq!(s.first_exchange(), None);
    }

    #[test]
    fn a_redo_takes_back_the_undo_note_only_while_it_is_last() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "one", "a", &[], true));
        s.record_undo();
        assert!(s.log().last().is_some_and(TurnRecord::is_note));
        assert!(s.take_back_undo());
        assert_eq!(s.turns(), 1);
        assert!(!s.take_back_undo());
    }

    #[test]
    fn what_kael_was_stopped_in_is_told_to_any_provider() {
        let mut s = Sessions::new();
        s.record_stopped("drop the old table");
        for p in [ProviderId::Claude, ProviderId::Codex] {
            let told = s.catch_up(p, "", 10_000).unwrap();
            assert!(told.contains("drop the old table") && told.contains(STOPPED_NOTE), "{told}");
        }
    }
}
