//! The text of `/providers` and the startup summary.

use crate::domain::availability;
use crate::domain::availability::State;
use crate::domain::login_hints::{unsupported_hint, unusable_here_hint};
use kael_shared::domain::duration_text::format_left;
use kael_shared::ALL_PROVIDERS;

use super::{BlockReason, Runtime};

impl Runtime {
    /// The text of `/providers`: probe results, then what has changed since.
    pub fn render(&self, now_ms: u64) -> String {
        let mut out = vec![availability::render::render(&self.avail)];
        out.extend(self.billing_lines());
        out.extend(self.readiness_lines(now_ms));
        out.extend(self.cooldown_lines(now_ms));
        out.extend(self.unusable_lines());
        out.extend(self.blocked_lines());
        out.extend(self.credit_lines());
        out.extend(self.pause_lines(now_ms));
        out.push(format!(
            "allowed: credits {}, per-token {}",
            yes_no(self.allow.credits),
            yes_no(self.allow.per_token)
        ));
        out.extend(self.overrides.notes.iter().map(|n| format!("override: {n}")));
        out.join("\n")
    }

    /// The compact startup view: only providers that are ready, any cooldowns carried
    /// over from earlier runs, and where to find the rest.
    pub fn render_summary(&self, now_ms: u64) -> String {
        let mut lines: Vec<String> = Vec::new();
        let usable = self.usable(now_ms);
        let available: Vec<_> = self.avail.iter().filter(|a| usable.has_provider(a.provider)).cloned().collect();
        let ready = availability::render::render_ready(&available);
        lines.push(if ready.is_empty() { "no provider is ready".to_string() } else { ready });
        lines.extend(self.cooldown_lines(now_ms));
        lines.push("/providers for details".to_string());
        lines.join("\n")
    }

    /// How each ready provider's CLI is funded, with the paid cap noted where the catalog's
    /// plan cannot be assumed.
    fn billing_lines(&self) -> Vec<String> {
        self.avail
            .iter()
            .filter(|a| a.state == State::Ready)
            .filter_map(|a| {
                let funding = self.fundings.get(a.provider)?;
                let cap = if funding.is_native() { "" } else { "; counts against the paid cap" };
                Some(format!("billing: {} {}{cap}", a.provider, funding.label(a.provider)))
            })
            .collect()
    }

    fn cooldown_lines(&self, now_ms: u64) -> Vec<String> {
        let cooldowns = self.current_cooldowns();
        ALL_PROVIDERS
            .iter()
            .filter_map(|p| Some(format!("{p} cooling for {}", format_left(cooldowns.active(*p, now_ms)?))))
            .collect()
    }

    /// One line per provider blocked for this session, with why and what clears it.
    fn blocked_lines(&self) -> Vec<String> {
        ALL_PROVIDERS
            .iter()
            .filter_map(|p| {
                let line = match self.blocked.get(p)? {
                    BlockReason::Auth => format!(
                        "{p} blocked this session: {}",
                        self.auth_failure_hint(*p)
                    ),
                    BlockReason::UnusableHere => {
                        format!("{p} blocked this session: {} (/new clears it)", unusable_here_hint(*p))
                    }
                    BlockReason::Unsupported => format!("{p} blocked this session: {}", unsupported_hint(*p)),
                };
                Some(line)
            })
            .collect()
    }

    /// One line per provider whose balance cannot pay, so `ready` above does not mislead.
    fn credit_lines(&self) -> Vec<String> {
        ALL_PROVIDERS
            .iter()
            .filter_map(|p| {
                if self.credit_unverified(*p) {
                    return Some(format!("{p} left out: balance could not be verified. Check the API key and connection, then /providers refresh"));
                }
                let reading = self.credit_reading(*p).filter(|r| r.empty())?;
                Some(format!("{p} left out: no credit ({}). Top up the account, then /providers refresh", reading.credit.text))
            })
            .collect()
    }

    fn unusable_lines(&self) -> Vec<String> {
        let mut models: Vec<_> = self.unusable_models.iter().collect();
        models.sort();
        models.into_iter().map(|(p, m)| format!("{p}:{m} refused by the provider, not offered")).collect()
    }
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "yes"
    } else {
        "no"
    }
}
