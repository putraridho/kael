//! Everything that fences in or watches the router, in one place: the privacy policy and its
//! audit log, the user's routing rules, the spend meter, the failover policy and the
//! provider scoreboard. [`crate::application::engine::Engine`] holds one [`Guards`] and asks it two things:
//! which of the usable models may take this turn ([`Guards::restrict`]) and what may leave
//! with the prompt ([`Guards::outgoing`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kael_backend::ProviderId;
use kael_session::domain::files_seen::FilesSeen;
use kael_shared::application::host::Host;
use crate::domain::spend::{Meter, PriceTable};
use kael_backend::Usage;
use kael_judgment::domain::security::is_security_sensitive;
use kael_catalog::domain::model_table::{TaskType, Usable};
use crate::domain::failover_policy::FailoverPolicy;
use crate::domain::privacy::outgoing::{self, Outgoing};
use crate::domain::privacy::verdict::Verdict;
use crate::domain::privacy::{locality, Locality, Policy};
use crate::application::privacy_audit::AuditLog;
use crate::application::ports::PrivacyAudit;
use crate::domain::privacy::audit::AuditRecord;
use std::sync::Arc;
use kael_routing::application::rule_files;
use kael_routing::domain::user_rules as routing_rules;
use kael_routing::domain::user_rules::Rules;
use crate::domain::scoreboard::Scoreboard;

/// What each provider gets of the conversation in front of the next prompt.
#[derive(Debug, Clone, Default)]
pub struct CatchUps {
    pub texts: Vec<(ProviderId, String)>,
    /// Those that may not have it for the files its turns had to do with, whatever the text says
    /// of them, each with why.
    pub refused: Vec<(ProviderId, String)>,
}

/// What `restrict` needs to know about the turn.
pub struct TurnFacts<'a> {
    pub root: &'a Path,
    pub prompt: &'a str,
    /// The catch-up text each provider that is behind would get in front of the prompt: what
    /// the privacy rules cover in it holds that provider back as much as the new prompt does.
    pub catch_ups: &'a CatchUps,
    /// Jev's task type, when it judged the turn.
    pub task: Option<TaskType>,
    /// Attached images, which leave the machine with the prompt.
    pub attached: &'a [PathBuf],
    /// The person pinned a model with `/model`: user routing rules step aside.
    pub pinned: bool,
    /// Models already tried this turn (a failover is under way when above 0).
    pub attempts: u32,
}

/// The models that may take the turn, and what was done to get there.
#[derive(Debug, Clone)]
pub struct Restricted {
    pub usable: Usable,
    /// Rules that fired, for the route line.
    pub notes: Vec<String>,
    /// Providers the privacy policy kept the prompt from, with why.
    pub blocked: Vec<(ProviderId, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Guards {
    pub home: Option<String>,
    pub privacy: Policy,
    pub audit: Option<AuditLog>,
    pub rules: Rules,
    pub prices: PriceTable,
    pub failover: FailoverPolicy,
    pub meter: Meter,
    pub scoreboard: Scoreboard,
    /// Lines of the settings files that could not be read, shown once by `/privacy`.
    pub problems: Vec<String>,
    /// What the files said when they were last read; `None` for guards that came from none.
    pub read: Option<Files>,
}

/// What the settings files of the user's state folder and the project say, as [`Guards`] go by it.
#[derive(Debug, Clone, PartialEq)]
pub struct Files {
    privacy: Policy,
    rules: Rules,
    rule_texts: rule_files::Texts,
    prices: PriceTable,
    failover: FailoverPolicy,
    /// When the failover settings were saved last, here or by another program.
    failover_saved: Option<std::time::SystemTime>,
    problems: Vec<String>,
}

impl Files {
    /// A file that is there but can't be read never lifts a limit: what it said when it was read
    /// last still holds, and before that nothing that costs money is used as a fallback.
    fn read(host: &dyn Host, state_dir: Option<&Path>, project: &Path, was: Option<&Self>) -> Self {
        let (privacy, privacy_errors) = super::privacy_files::load(host, state_dir, project);
        let mut problems: Vec<String> = privacy_errors.iter().map(|(file, e)| format!("{}: {e}", file.display())).collect();
        let (rule_texts, unread) = rule_files::read(state_dir, project, was.map_or(&[], |was| &was.rule_texts));
        problems.extend(unread);
        let (rules, rule_errors) = rule_files::parse(&rule_texts);
        problems.extend(rule_errors.iter().map(|e| format!("routing.rules line {}: {}", e.line, e.message)));
        let failover = super::guard_store::load_failover(host, state_dir).unwrap_or_else(|e| {
            problems.push(format!("could not read the failover settings: {e}; no paid model is used as a fallback"));
            was.map_or(FailoverPolicy { paid_fallback: false, ..FailoverPolicy::default() }, |was| was.failover)
        });
        Self {
            privacy: privacy.with_local_only(says_local_only(host.env("JEV_LOCAL_ONLY").as_deref())),
            rules,
            rule_texts,
            prices: super::guard_store::load_prices(host, state_dir),
            failover,
            failover_saved: state_dir.and_then(super::guard_store::failover_saved),
            problems,
        }
    }
}

/// Whether the `KAEL_LOCAL_ONLY` setting turns local-only mode on. Anything but a plain "off" does:
/// a value with a slip in it must not send online what the person meant to keep here. A note after it,
/// as in `0 # at home`, is no part of it.
pub(crate) fn says_local_only(setting: Option<&str>) -> bool {
    let setting = setting.map(kael_shared::domain::switch::without_note);
    setting.is_some_and(|value| !value.trim().is_empty()) && !kael_shared::domain::switch::switched_off(setting)
}

impl Guards {
    /// Use the detected funding of each provider's CLI to tell paid from plan use.
    pub fn set_fundings(&mut self, fundings: kael_providers::domain::funding::Fundings) {
        self.meter.set_fundings(fundings);
    }

    /// Whether using `model` is paid use under the detected funding.
    pub fn is_paid(&self, provider: ProviderId, model: &str) -> bool {
        self.meter.is_paid(provider, model)
    }

    /// Whether a paid model may be picked: the attempt is the first of its turn, or
    /// paid-fallback is on.
    pub fn may_pay(&self, attempts: u32) -> bool {
        self.failover.paid_fallback || attempts == 0
    }

    /// Record what a finished attempt used in the session's meter.
    pub fn record_spend(&mut self, provider: ProviderId, model: &str, usage: &Usage) {
        self.meter.record(provider, model, usage, &self.prices);
    }

    /// Every setting file of the user's state folder and the project. A missing file is
    /// the default; a broken line is kept in `problems` and skipped. `JEV_LOCAL_ONLY=1`
    /// turns local-only mode on whatever the files say.
    pub fn load(host: &dyn Host, audit: Arc<dyn PrivacyAudit>, state_dir: Option<&Path>, project: &Path) -> Self {
        let files = Files::read(host, state_dir, project, None);
        Self {
            home: host.home(),
            privacy: files.privacy.clone(),
            audit: state_dir.map(|dir| AuditLog::in_state_dir(dir, audit)),
            rules: files.rules.clone(),
            prices: files.prices.clone(),
            failover: files.failover,
            problems: files.problems.clone(),
            read: Some(files),
            ..Self::default()
        }
    }

    /// Take in what changed in the settings files since they were last read: another program, or
    /// the person in an editor, may have set a limit while this conversation was open. What was set
    /// for this session alone stays, but never against a file: local-only mode turned on here holds,
    /// and one a file turns on holds too.
    pub fn refresh(&mut self, host: &dyn Host, state_dir: Option<&Path>, project: &Path) {
        let Some(was) = &self.read else { return };
        let now = Files::read(host, state_dir, project, Some(was));
        if now == *was {
            return;
        }
        self.privacy = now.privacy.clone().in_session(&self.privacy);
        if now.failover != was.failover || now.failover_saved != was.failover_saved {
            self.failover = now.failover;
        }
        self.rules = now.rules.clone();
        self.prices = now.prices.clone();
        self.problems = now.problems.clone();
        self.read = Some(now);
    }

    /// Narrow `usable` for this turn: privacy policy, failover policy, then the user's routing
    /// rules. `Err` is a plain sentence when a step that started with models left none.
    pub fn restrict(&self, usable: &Usable, turn: &TurnFacts) -> Result<Restricted, String> {
        let verdict = self.verdict(turn);
        let blocked: Vec<(ProviderId, String)> =
            kael_shared::ALL_PROVIDERS.into_iter().filter(|p| usable.has_provider(*p)).filter_map(|p| verdict.denial(p).map(|why| (p, why))).collect();
        let mut current = usable.filter(|p, _| verdict.permits(p));
        if current.is_empty() && !usable.is_empty() {
            return Err(verdict.refusal_line());
        }
        if !self.may_pay(turn.attempts) {
            let free = current.filter(|p, m| !self.meter.is_paid(p, m));
            if free.is_empty() && !current.is_empty() {
                return Err("only models that cost money are left, and paid-fallback is off (/failover)".into());
            }
            current = free;
        }
        let mut notes = Vec::new();
        if !turn.pinned && !self.rules.is_empty() {
            let facts = routing_rules::Facts::new(turn.root, turn.prompt, turn.task, self.home.as_deref());
            let applied = self.rules.apply(&current, &facts)?;
            current = applied.usable;
            notes = applied.notes;
        }
        Ok(Restricted { usable: current, notes, blocked })
    }

    /// The privacy policy's verdict on `text` (and the `attached` files). With no rules no
    /// path in it can matter, so the text is not scanned for paths: that scan is most of the
    /// cost of checking a long catch-up or handoff, for a verdict that is the same either way.
    fn check(&self, root: &Path, text: &str, attached: &[std::path::PathBuf]) -> Verdict {
        if self.privacy.rule_count() == 0 {
            return self.privacy.check(root, "", &[], self.home.as_deref());
        }
        self.privacy.check(root, text, attached, self.home.as_deref())
    }

    /// The privacy policy's verdict on this turn: the prompt, and for each provider that is
    /// behind, the catch-up it would get with it.
    pub fn verdict(&self, turn: &TurnFacts) -> Verdict {
        let mut verdict = self.check(turn.root, turn.prompt, turn.attached);
        for (provider, text) in &turn.catch_ups.texts {
            let theirs = self.check(turn.root, &format!("{text}\n{}", turn.prompt), turn.attached);
            verdict.take_denial(*provider, &theirs);
        }
        for (provider, why) in &turn.catch_ups.refused {
            verdict.deny(*provider, why);
        }
        verdict
    }

    /// The privacy policy's verdict on a conversation whose turns had to do with `files`.
    pub fn verdict_on_files(&self, root: &Path, files: &BTreeMap<ProviderId, FilesSeen>) -> Verdict {
        self.privacy.check_files(root, files, self.home.as_deref())
    }

    /// The privacy policy alone, for a turn that goes to `provider` whatever routing says
    /// (routing off). `Err` is the refusal sentence; the refusal is audited.
    pub fn privacy_allows(&self, provider: ProviderId, turn: &TurnFacts, now_ms: u64) -> Result<(), String> {
        let verdict = self.verdict(turn);
        match verdict.denial(provider) {
            None => Ok(()),
            Some(why) => {
                if turn.attempts == 0 {
                    self.audit_blocked(&[(provider, why)], now_ms);
                }
                Err(verdict.refusal_line())
            }
        }
    }

    /// Whether the policy lets this text leave the machine at all (some cloud provider may
    /// have it). The Jev classifier is a cloud service too, so it is not asked otherwise.
    pub fn may_leave(&self, root: &Path, text: &str, attached: &[std::path::PathBuf]) -> bool {
        may_leave_for_some(&self.check(root, text, attached))
    }

    /// [`Guards::may_leave`] for what was said in a conversation whose turns had to do with `files`.
    pub fn may_leave_with(&self, root: &Path, files: &BTreeMap<ProviderId, FilesSeen>) -> bool {
        self.privacy.rule_count() == 0 || may_leave_for_some(&self.verdict_on_files(root, files))
    }

    /// The prompt as it may leave for `provider`, after the secret scan; the audit log
    /// gets a line saying what was sent.
    pub fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> Outgoing {
        self.sent(outgoing::prepare(&self.privacy, prompt), provider, model, now_ms)
    }

    /// The audit log gets a line for the chat that `provider` copies: it goes to the model whole
    /// (`bytes`), with the prompt that has a line of its own, and as it is: its secrets went there
    /// before.
    pub fn audit_copied(&self, bytes: usize, provider: ProviderId, model: &str, now_ms: u64) {
        if let Some(log) = &self.audit {
            log.record(&AuditRecord { prompt_bytes: bytes, ..AuditRecord::sent(now_ms, provider, model, &Outgoing { prompt: String::new(), redacted: Vec::new() }) });
        }
    }

    /// [`Guards::outgoing`] for a prompt put together from texts that were cut, whose secrets were
    /// blanked before that ([`Guards::blank_secrets`]): the audit log names those that stand in it.
    pub fn outgoing_of_blanked(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> Outgoing {
        let mut out = outgoing::prepare(&self.privacy, prompt);
        if self.privacy.redacts() {
            out.redacted = kael_shared::domain::secrets::blanked(&out.prompt);
        }
        self.sent(out, provider, model, now_ms)
    }

    fn sent(&self, out: Outgoing, provider: ProviderId, model: &str, now_ms: u64) -> Outgoing {
        if let Some(log) = &self.audit {
            log.record(&AuditRecord::sent(now_ms, provider, model, &out));
        }
        out
    }

    /// A message the person typed while a turn runs on `provider`, as it may be added to that
    /// turn: `None` when the privacy policy does not let this text go to `provider`, or when it
    /// may be security work and that is OpenCode's Go plan (it then waits as a turn of its own,
    /// where routing decides), else with its secrets blanked and the audit log told, as for a prompt.
    pub fn steer_text(&self, root: &Path, text: &str, provider: ProviderId, model: &str, now_ms: u64) -> Option<String> {
        if provider == ProviderId::OpenCodeGo && is_security_sensitive(text) {
            return None;
        }
        self.check(root, text, &[]).permits(provider).then(|| self.outgoing(text, provider, model, now_ms).prompt)
    }

    /// `text` with its secrets blanked as a prompt's are, nothing audited (for a file a model
    /// may read, not a message sent).
    pub fn blank_secrets(&self, text: &str) -> String {
        outgoing::prepare(&self.privacy, text).prompt
    }

    /// Whether the privacy policy lets `text` go to `provider` (nothing is audited or changed).
    pub fn text_permitted(&self, root: &Path, text: &str, provider: ProviderId) -> bool {
        self.check(root, text, &[]).permits(provider)
    }

    /// Whether the policy has a rule that could keep some text from a provider.
    pub fn may_refuse_text(&self) -> bool {
        self.privacy.rule_count() > 0
    }

    /// Note in the audit log that the policy kept the prompt from providers.
    pub fn audit_blocked(&self, blocked: &[(ProviderId, String)], now_ms: u64) {
        if let Some(log) = &self.audit {
            for (provider, why) in blocked {
                log.record(&AuditRecord::blocked(now_ms, *provider, why.clone()));
            }
        }
    }
}

fn may_leave_for_some(verdict: &Verdict) -> bool {
    kael_shared::ALL_PROVIDERS.into_iter().filter(|p| locality(*p) == Locality::Cloud).any(|p| verdict.permits(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::privacy::Source;

    fn facts<'a>(prompt: &'a str, attempts: u32) -> TurnFacts<'a> {
        TurnFacts { root: Path::new("/w"), prompt, catch_ups: const { &CatchUps { texts: Vec::new(), refused: Vec::new() } }, task: None, attached: &[], pinned: false, attempts }
    }

    fn all() -> Usable {
        Usable::all_of(kael_shared::ALL_PROVIDERS)
    }

    fn has(u: &Usable, p: ProviderId) -> bool {
        !u.filter(|q, _| q == p).is_empty()
    }

    fn guards(privacy: &str) -> Guards {
        Guards { privacy: Policy::parse(privacy, Source::User).0, ..Guards::default() }
    }

    #[test]
    fn the_default_changes_nothing() {
        let r = Guards::default().restrict(&all(), &facts("anything", 0)).unwrap();
        assert!(r.blocked.is_empty() && r.notes.is_empty());
        assert!(kael_shared::ALL_PROVIDERS.iter().all(|p| has(&r.usable, *p)));
    }

    #[test]
    fn privacy_removes_providers_and_says_who() {
        let g = guards("block secrets/** from deepseek");
        let r = g.restrict(&all(), &facts("fix secrets/a.yml", 0)).unwrap();
        assert!(!has(&r.usable, ProviderId::DeepSeek) && has(&r.usable, ProviderId::Claude));
        assert_eq!(r.blocked.len(), 1);
        assert_eq!(r.blocked[0].0, ProviderId::DeepSeek);
        let g = guards("local-only on");
        assert!(g.restrict(&all(), &facts("x", 0)).unwrap_err().contains("local-only"));
        assert!(g.restrict(&Usable::default(), &facts("x", 0)).unwrap().usable.is_empty());
    }

    /// The inspection's reproduction: Codex configured with a custom model provider is
    /// controlled like paid use, so the paid-fallback switch applies to it.
    #[test]
    fn a_custom_codex_backend_is_held_by_the_failover_switch() {
        use kael_providers::domain::funding::{Funding, Fundings};
        let mut g = Guards { failover: FailoverPolicy { paid_fallback: false, ..FailoverPolicy::default() }, ..Guards::default() };
        assert!(has(&g.restrict(&all(), &facts("x", 1)).unwrap().usable, ProviderId::Codex), "the ChatGPT plan is not paid use");
        g.set_fundings(Fundings::default().with(ProviderId::Codex, Funding::Custom));
        assert!(has(&g.restrict(&all(), &facts("x", 0)).unwrap().usable, ProviderId::Codex));
        assert!(!has(&g.restrict(&all(), &facts("x", 1)).unwrap().usable, ProviderId::Codex));
    }

    #[test]
    fn paid_fallback_off_blocks_paid_models_only_during_a_failover() {
        let g = Guards { failover: FailoverPolicy { paid_fallback: false, ..FailoverPolicy::default() }, ..Guards::default() };
        assert!(has(&g.restrict(&all(), &facts("x", 0)).unwrap().usable, ProviderId::DeepSeek));
        let r = g.restrict(&all(), &facts("x", 1)).unwrap();
        assert!(!has(&r.usable, ProviderId::DeepSeek) && has(&r.usable, ProviderId::Codex));
        let err = g.restrict(&Usable::all_of([ProviderId::DeepSeek]), &facts("x", 1)).unwrap_err();
        assert!(err.contains("paid-fallback is off"), "{err}");
    }

    #[test]
    fn user_rules_apply_after_policy_and_a_pin_skips_them() {
        let (rules, _) = Rules::parse("only codex");
        let g = Guards { rules, ..guards("block x/** from codex") };
        let err = g.restrict(&all(), &facts("see x/a", 0)).unwrap_err();
        assert!(err.contains("only codex"), "{err}");
        let r = g.restrict(&all(), &facts("hello", 0)).unwrap();
        assert!(has(&r.usable, ProviderId::Codex) && !has(&r.usable, ProviderId::Claude));
        assert_eq!(r.notes, vec!["rule: only codex"]);
        let pinned = TurnFacts { pinned: true, ..facts("hello", 0) };
        assert!(has(&g.restrict(&all(), &pinned).unwrap().usable, ProviderId::Claude));
    }

    #[test]
    fn a_path_named_in_an_earlier_turn_still_holds_a_provider_back() {
        let g = guards("block secrets/** from codex");
        let behind = CatchUps { texts: vec![(ProviderId::Codex, "look at secrets/prod.yml\nit sets the key".to_string())], ..CatchUps::default() };
        let later = TurnFacts { catch_ups: &behind, ..facts("continue", 0) };
        let r = g.restrict(&all(), &later).unwrap();
        assert!(!has(&r.usable, ProviderId::Codex) && has(&r.usable, ProviderId::Claude));
        assert!(has(&g.restrict(&all(), &facts("continue", 0)).unwrap().usable, ProviderId::Codex));
    }

    #[test]
    fn a_catch_up_only_holds_back_the_provider_it_goes_to() {
        let g = guards("only claude for secrets/**");
        let behind = CatchUps { texts: vec![(ProviderId::Gemini, "git status:\n M secrets/prod.yml".to_string())], ..CatchUps::default() };
        let r = g.restrict(&all(), &TurnFacts { catch_ups: &behind, ..facts("continue", 0) }).unwrap();
        assert!(!has(&r.usable, ProviderId::Gemini), "the catch-up names a covered path");
        assert!(has(&r.usable, ProviderId::Codex), "a provider that is current gets only the prompt");
        assert!(has(&r.usable, ProviderId::Claude));
    }

    #[test]
    fn outgoing_blanks_secrets_and_audits_without_the_secret() {
        let d = std::env::temp_dir().join(format!("jev-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = Guards { audit: Some(AuditLog::in_state_dir(&d, Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit))), ..Guards::default() };
        let out = g.outgoing("use DB_PASSWORD=hunter2hunter2", ProviderId::Claude, "opus", 7);
        assert_eq!(out.prompt, "use DB_PASSWORD=[REDACTED:named-secret]");
        g.audit_blocked(&[(ProviderId::Grok, "local-only mode is on".into())], 8);
        let raw = std::fs::read_to_string(d.join("privacy-audit.jsonl")).unwrap();
        assert_eq!(raw.lines().count(), 2);
        assert!(!raw.contains("hunter2"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn files_load_and_problems_are_kept() {
        let base = std::env::temp_dir().join(format!("jev-guard-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (state, project) = (base.join("s"), base.join("p"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(project.join(".jev")).unwrap();
        std::fs::write(state.join("privacy.rules"), "block a/** from grok\nnonsense\n").unwrap();
        std::fs::write(state.join("routing.rules"), "prefer claude\n").unwrap();
        std::fs::write(state.join("failover"), "max-attempts 2").unwrap();
        let g = Guards::load(&kael_shared::infrastructure::system_host::SystemHost, Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit), Some(&state), &project);
        assert_eq!(g.privacy.rule_count(), 1);
        assert_eq!(g.problems.len(), 1);
        assert_eq!(g.failover.max_attempts, Some(2));
        assert!(!g.rules.is_empty() && g.audit.is_some());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_limit_set_in_a_file_counts_from_the_next_look_and_one_set_for_the_session_stays() {
        let base = std::env::temp_dir().join(format!("jev-guard-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (state, project) = (base.join("s"), base.join("p"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        let host = kael_shared::infrastructure::system_host::SystemHost;
        let mut g = Guards::load(&host, Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit), Some(&state), &project);
        assert!(g.failover.paid_fallback && !g.privacy.local_only());
        g.failover.paid_fallback = false;
        g.privacy.set_local_only(true).unwrap();
        g.refresh(&host, Some(&state), &project);
        assert!(!g.failover.paid_fallback && g.privacy.local_only(), "no file changed");
        g.failover.paid_fallback = true;

        std::fs::write(state.join("failover"), "paid-fallback off").unwrap();
        std::fs::write(state.join("privacy.rules"), "block a/** from grok\n").unwrap();
        std::fs::write(state.join("routing.rules"), "prefer claude\n").unwrap();
        g.refresh(&host, Some(&state), &project);
        assert!(!g.failover.paid_fallback && !g.rules.is_empty());
        assert_eq!((g.privacy.rule_count(), g.privacy.local_only()), (1, true), "local-only was turned on here");
        g.privacy.set_local_only(false).unwrap();
        std::fs::write(state.join("privacy.rules"), "local-only on\n").unwrap();
        g.refresh(&host, Some(&state), &project);
        assert!(g.privacy.local_only() && g.privacy.set_local_only(false).is_err(), "a file's word is not the session's to undo");

        std::fs::remove_file(state.join("failover")).unwrap();
        std::fs::create_dir(state.join("failover")).unwrap();
        g.refresh(&host, Some(&state), &project);
        assert!(!g.failover.paid_fallback, "a folder in its place can't be read, so what it said last still holds");
        let fresh = Guards::load(&host, Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit), Some(&state), &project);
        assert!(!fresh.failover.paid_fallback && fresh.problems.iter().any(|p| p.contains("failover")), "{:?}", fresh.problems);

        let mut own = Guards::default();
        own.refresh(&host, Some(&state), &project);
        assert!(!own.privacy.local_only(), "guards that came from no file are left alone");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn local_only_is_off_only_when_the_setting_plainly_says_so() {
        for on in ["1", "on", "True", "YES", "1 # work laptop", "ture"] {
            assert!(says_local_only(Some(on)), "{on}");
        }
        for off in [None, Some(""), Some(" "), Some("0"), Some("Off"), Some("no"), Some("false"), Some("0 # at home")] {
            assert!(!says_local_only(off), "{off:?}");
        }
    }
}
