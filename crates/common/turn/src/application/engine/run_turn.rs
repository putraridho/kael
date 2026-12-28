//! One turn from prompt to report: judge it, snapshot the tree, run the attempts.

use kael_session::domain::turn_status::TurnStatus;
use kael_changes::application::track_turn::{snapshot_until, summarize_until};
use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::snapshot::Snapshot;
use kael_changes::domain::turn_activity::TurnActivity;
use kael_judgment::domain::local_judge::is_security_work;
use kael_judgment::domain::want::CodeWant;
use kael_providers::domain::availability::{Availability, State};
use kael_shared::ProviderId;
use crate::application::cancel::{stop_signal, Cancel};
use crate::application::judged::Judged;
use crate::application::ports::Ui;
use crate::application::turn_report::TurnReport;
use crate::domain::checkpoints::Checkpoint;
use crate::domain::plan_notes;
use super::{Engine, TurnWork};

impl Engine {
    /// Run one user turn that cannot be cancelled.
    pub async fn run(&mut self, prompt: &str, ui: &mut dyn Ui) -> TurnReport {
        self.run_cancellable(prompt, ui, &Cancel::new()).await
    }

    /// Run one user turn that `cancel` can stop: the Jev call and the running CLI (with
    /// everything it started) are dropped at once, and the report says
    /// [`TurnStatus::Cancelled`].
    pub async fn run_cancellable(&mut self, prompt: &str, ui: &mut dyn Ui, cancel: &Cancel) -> TurnReport {
        self.turn_asked_ms = Some((self.now)());
        self.refresh_guards();
        let at = if self.surface == Default::default() { "" } else { "in the kael terminal, " };
        if let Some(news) = self.folder_news(at) {
            ui.note(&format!("[folders] {news}"));
        }
        if let Some(news) = self.settings_news(at) {
            ui.note(&format!("[settings] {news}"));
        }
        let words = self.own_words.take();
        let judged = tokio::select! {
            j = self.judge_with_words(prompt, words.as_deref(), ui) => j,
            _ = cancel.cancelled() => {
                self.images.clear();
                self.settle_asks();
                return self.cancelled_report(prompt, None, 0, ui);
            }
        };
        let (judged, work) = judged;
        let report = self.run_work(prompt, judged, work, ui, cancel).await;
        self.images.clear();
        report
    }

    /// Judge `prompt`, and by themselves the `words` in it that the person wrote, when the whole is
    /// security work and they do not say so. It is asked only where it makes a difference: with a
    /// provider that gets no security work.
    async fn judge_with_words(&self, prompt: &str, words: Option<&str>, ui: &mut dyn Ui) -> (Judged, TurnWork) {
        let whole = self.judged_text(prompt);
        let judged = self.judge(&whole, ui).await;
        let mut work = TurnWork { text: words.map_or_else(|| whole.clone(), |words| self.judged_text(words)), ..TurnWork::default() };
        let barred = |a: &Availability| matches!(a.provider, ProviderId::DeepSeek | ProviderId::Grok | ProviderId::OpenCodeGo) && a.state == State::Ready;
        if work.text != whole && judged.is_security(&whole) && !is_security_work(&work.text) && self.runtime.avail.iter().any(barred) {
            let alone = self.judge(&work.text, ui).await;
            work.alone = (!alone.is_security(&work.text)).then(|| alone.into());
        }
        (judged, work)
    }

    /// `prompt` as it is judged ([`plan_notes::for_judging`]).
    pub(super) fn judged_text(&self, prompt: &str) -> String {
        let plan = if prompt.trim() == plan_notes::BUILD { self.plan() } else { None };
        plan_notes::for_judging(prompt, &plan.unwrap_or_default())
    }

    /// Ask Jev. The only network call of a turn before the CLI starts.
    pub(super) async fn judge(&self, prompt: &str, ui: &mut dyn Ui) -> Judged {
        if self.uncensored_asked() || self.calling_back.is_some() {
            return if self.enabled {
                Judged::Providers(None)
            } else {
                Judged::Legacy(CodeWant::unasked(self.sticky.tier.unwrap_or(1), "no judgment needed (Jev not asked)", prompt))
            };
        }
        let recent_raw = self.sessions.recent_context(3, 300);
        let previous_raw = self.previous.as_ref().map(|(p, r)| format!("{p}\n{r}")).unwrap_or_default();
        let everything = format!("{prompt}\n{recent_raw}\n{previous_raw}");
        if !self.guards.may_leave(&self.dir, &everything, &self.images) || !self.guards.may_leave_with(&self.dir, &self.sessions.files()) {
            ui.note("[jev] not asked: the privacy policy keeps this prompt on this machine");
            return if self.enabled {
                Judged::Providers(None)
            } else {
                Judged::Legacy(CodeWant::unasked(self.sticky.tier.unwrap_or(1), "jev not asked (privacy policy)", prompt))
            };
        }
        let cascade_off = kael_shared::domain::switch::switched_off(self.host.env("JEV_CASCADE").as_deref());
        if self.router.jev_configured() && !cascade_off && self.images.is_empty()
            && kael_judgment::domain::cascade::settled_locally(prompt, self.previous.is_some() || self.sessions.turns() > 0)
        {
            return if self.enabled {
                Judged::Providers(None)
            } else {
                Judged::Legacy(CodeWant::unasked(self.sticky.tier.unwrap_or(1), "short follow-up, same model (Jev not asked)", prompt))
            };
        }
        let images = if self.router.jev_configured() && self.guards.privacy.rule_count() == 0 {
            let (asked, attached, dir) = (prompt.to_string(), self.images.clone(), self.dir.clone());
            tokio::task::spawn_blocking(move || crate::application::routing_images::for_routing(&asked, &attached, &dir)).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let blank = |text: &str| crate::domain::privacy::outgoing::prepare(&self.guards.privacy, text).prompt;
        let (prompt, recent) = (blank(prompt), blank(&recent_raw));
        let previous_pair = self.previous.as_ref().map(|(p, r)| (blank(p), blank(r)));
        if !self.enabled {
            let want = self.router.code_want_seeing(&prompt, &recent, self.sticky.tier.unwrap_or(1), &images).await;
            if want.reason.starts_with("jev unavailable") && self.router.jev_configured() {
                ui.note(&format!("[jev] {}; keeping current model", want.reason));
            }
            return Judged::Legacy(want);
        }
        let previous = previous_pair.as_ref().map(|(p, r)| (p.as_str(), r.as_str()));
        let want = self.router.provider_want_seeing(&prompt, &recent, previous, self.asks_about_teams(&prompt), &images).await;
        if want.is_none() && self.router.jev_configured() {
            ui.note("[jev] unavailable (timeout or error); routing without its judgment");
        }
        Judged::Providers(want)
    }

    /// Run a turn whose Jev judgment is already in hand: choose, hand off, run, and
    /// fail over. Split from [`Engine::run`] so everything after the network call is
    /// testable with fake backends.
    pub async fn run_judged(&mut self, prompt: &str, judged: Judged, ui: &mut dyn Ui) -> TurnReport {
        self.run_judged_cancellable(prompt, judged, ui, &Cancel::new()).await
    }

    /// [`Engine::run_judged`] that `cancel` can stop. Around the turn proper it takes
    /// the working-tree snapshots (for [`TurnReport::changes`]) and saves the session.
    pub async fn run_judged_cancellable(&mut self, prompt: &str, judged: Judged, ui: &mut dyn Ui, cancel: &Cancel) -> TurnReport {
        let work = TurnWork { text: self.judged_text(prompt), ..TurnWork::default() };
        self.run_work(prompt, judged, work, ui, cancel).await
    }

    async fn run_work(&mut self, prompt: &str, judged: Judged, work: TurnWork, ui: &mut dyn Ui, cancel: &Cancel) -> TurnReport {
        if let Some(ignored) = self.asked.unclear_clause() {
            ui.note(&format!("[route] {ignored}"));
        }
        self.work = work;
        let mut before: Option<Snapshot> = None;
        let logged_from = self.sessions.turns();
        self.rewound = None;
        self.undone = None;
        self.turn_asked_ms.get_or_insert_with(|| (self.now)());
        self.turn_activity = TurnActivity::default();
        self.turn_started_ms = self.host.now_ms();
        if std::mem::take(&mut self.only_opened) && self.saves_mode {
            self.save_mode();
        }
        self.quality.begin_turn();
        self.begin_plan(ui);
        if judged.signals(prompt).is_some_and(|s| s.source == kael_routing::domain::decide::SignalSource::Jev && s.correction_p.is_some_and(|p| p >= 0.8))
            && self.previous.is_some() && self.quality.prior.is_some()
        {
            self.quality.corrected = true;
            let past = self.quality.past.get_mut();
            past.outcomes.reject_correction(&self.dir.display().to_string());
            past.records = past.outcomes.records();
        }
        self.turn_trial = self.begin_trial_turn(&judged);
        self.turn_route = None;
        self.turn_skipped.clear();
        self.tell_check_context();
        let security = self.work.alone.is_none() && judged.is_security(&self.judged_text(prompt));
        let mut report = self.run_attempts(prompt, judged, ui, cancel, &mut before).await;
        report.route = self.turn_route.take();
        report.skipped = std::mem::take(&mut self.turn_skipped);
        report.attempt_usage = std::mem::take(&mut self.quality.attempt_usage);
        self.end_check_context(report.attempts > 0);
        if report.attempts > 0 {
            self.note_security(security);
            if report.status != TurnStatus::Answered || !self.quality.answer_checked {
                report.changes = self.changes_since(before, self.turn_activity.clone(), cancel, report.status != TurnStatus::Cancelled).await;
                self.quality.verify_ms += self.verify_report(&mut report, ui, cancel).await;
            }
            self.grade(&mut report, self.quality.verify_ms);
            self.end_plan(report.status == TurnStatus::Answered, ui);
            self.last_changes = report.changes.clone();
            self.claim_summaries(report.changes.as_ref());
            if let Some(changes) = report.changes.clone() {
                self.checkpoints.push(Checkpoint { turn: logged_from, changes });
            }
            self.save_quietly();
        }
        self.so_far.end();
        self.end_trial_turn(self.turn_trial, &report);
        self.settle_asks();
        self.turn_asked_ms = None;
        report
    }

    /// The working tree as a [`Snapshot`], or `None` (changes are not tracked, not a repo,
    /// git failed, or `cancel` fired while `honor_cancel`; git then finishes in the background).
    pub(super) async fn snapshot_tree(&self, cancel: &Cancel, honor_cancel: bool) -> Option<Snapshot> {
        if !self.track_changes {
            return None;
        }
        snapshot_until(self.working_tree.clone()?, self.dir.clone(), stop_signal(cancel, honor_cancel)).await
    }

    /// What differs from the `before` snapshot now; `None` if there is no `before`, git
    /// fails, or nothing changed.
    pub(super) async fn changes_since(&self, before: Option<Snapshot>, activity: TurnActivity, cancel: &Cancel, honor_cancel: bool) -> Option<ChangeSummary> {
        let before = before?;
        let after = self.snapshot_tree(cancel, honor_cancel).await?;
        let activity = self.with_others(activity);
        let summary = summarize_until(self.working_tree.clone()?, self.dir.clone(), before, after, activity, stop_signal(cancel, honor_cancel)).await?;
        (!summary.is_empty()).then_some(summary)
    }
}
