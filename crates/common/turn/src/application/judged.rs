//! What Jev said about one turn.

use serde_json::Value;

use kael_judgment::domain::want::{CodeWant, ProviderWant};
use kael_judgment::domain::orchestration::Orchestration;
use kael_judgment::domain::local_judge;
use kael_judgment::domain::security::{security_level, Security};
use kael_routing::domain::decide::{is_security_work, SignalSource, Signals};

/// What Jev (or the legacy tier judgment) said about one turn.
pub enum Judged {
    /// Provider routing; `None` when Jev was unavailable or not asked.
    Providers(Option<ProviderWant>),
    /// Routing off: the tier judgment alone, over every ready provider.
    Legacy(CodeWant),
}

impl Judged {
    pub(super) fn signals(&self, prompt: &str) -> Option<Signals> {
        let security = security_level(prompt);
        let mut signals = match self {
            Self::Providers(Some(w)) => Some(Signals::from(w)),
            Self::Providers(None) => Some(local_signals(prompt)),
            Self::Legacy(_) => None,
        };
        if let Some(signals) = &mut signals {
            signals.security_keywords = signals.security_keywords.max(security);
        }
        signals
    }

    /// Whether `prompt`, which this judges, is security work.
    pub(super) fn is_security(&self, prompt: &str) -> bool {
        self.is_security_by(self.signals(prompt).as_ref())
    }

    /// [`Judged::is_security`] by the `signals` of the prompt.
    pub(super) fn is_security_by(&self, signals: Option<&Signals>) -> bool {
        match self {
            Self::Legacy(want) => want.security,
            Self::Providers(_) => signals.is_some_and(is_security_work),
        }
    }

    /// Jev's numbers for the turn log; the local rules' when Jev gave none.
    pub(super) fn log_signals(&self) -> Value {
        match self {
            Self::Providers(Some(w)) => w.signals.to_json(),
            Self::Providers(None) => serde_json::json!({ "source": "local_rules" }),
            Self::Legacy(w) => w.signals.to_json(),
        }
    }
}

/// What the local rules make of `prompt`, as routing signals. Never says "very hard" or
/// "correction", which keywords cannot judge; the security keyword scan is added by the caller.
fn local_signals(prompt: &str) -> Signals {
    let j = local_judge::judge(prompt);
    Signals {
        source: SignalSource::LocalRules,
        task: j.task,
        task_confidence: j.task_confidence,
        very_hard_p: 0.0,
        security_p: 0.0,
        edit_p: j.edit_p,
        continues_p: j.continues_p,
        correction_p: None,
        orchestration: Orchestration::default(),
        security_keywords: Security::None,
    }
}
