//! What a failed attempt teaches the router: limits, refused models, login and
//! directory blocks.

use std::collections::HashSet;

use kael_backend::{ErrorKind, ProviderId, TurnError};
use kael_catalog::domain::model_table::every_model_of;
use crate::domain::funding::Funding;
use crate::domain::login_hints::{login_target, unsupported_hint, unusable_here_hint};

use super::{BlockReason, Runtime};

impl Runtime {
    pub(super) fn grok_uses_api_key(&self, provider: ProviderId) -> bool {
        provider == ProviderId::Grok && self.fundings.of(provider) == Funding::ApiKey
    }

    pub(super) fn auth_failure_hint(&self, provider: ProviderId) -> String {
        if self.grok_uses_api_key(provider) {
            return "configured for API key authentication. Check XAI_API_KEY, or unset it in the environment and jev-router env file to use your saved Grok login. Then run /providers refresh".into();
        }
        format!("not logged in or the login expired (log in to {} again, then /providers refresh)", login_target(provider))
    }

    /// Apply what a failed attempt teaches the router and say what happens next. Shared by a
    /// turn's failover ([`kael_turn::application::engine::Engine`]) and by orchestration workers
    /// ([`kael_orchestration::application::delegator::Delegator`]) so a limit, a login or an
    /// entitlement is handled one way everywhere.
    ///
    /// Every failure adds at least the failed model to `excluded`, so a caller that keeps trying
    /// until routing finds nothing usable always stops. A failure that would hit every model of
    /// the provider (a login, a folder, a retired CLI, a refusal, an answer that its environment
    /// stopped it, or a network/server failure) adds all of them; a passing one
    /// (a stall, an empty answer, anything unrecognised) adds the provider's
    /// other models after its second failure in the same turn. `Some` is the note for "try the
    /// next model". `None` only for [`ErrorKind::ToolDenied`] (the user's own tool rules) and
    /// [`ErrorKind::FolderGone`] (the working folder is gone), which every model would hit, so
    /// the caller stops.
    pub fn react(
        &mut self,
        provider: ProviderId,
        model: &str,
        err: &TurnError,
        excluded: &mut HashSet<(ProviderId, String)>,
        now: u64,
    ) -> Option<String> {
        self.note_failure(provider, model, &err.kind, now);
        excluded.insert((provider, model.to_string()));
        let skip_provider = |excluded: &mut HashSet<(ProviderId, String)>| excluded.extend(every_model_of(provider));
        match &err.kind {
            ErrorKind::Quota { resets_at } => {
                self.cool_down(provider, resets_at.as_deref(), now);
                let when = resets_at.as_deref().map(|r| format!(" (resets {r})")).unwrap_or_default();
                Some(format!("{provider} hit its limit{when}: trying the next model"))
            }
            ErrorKind::ModelQuota { resets_at } => {
                self.mark_unusable(provider, model);
                if provider == ProviderId::Gemini && !model.starts_with("gemini-") && err.message.to_ascii_lowercase().contains("third-party") {
                    for (_, id) in every_model_of(provider) {
                        if !id.starts_with("gemini-") {
                            self.mark_unusable(provider, &id);
                            excluded.insert((provider, id));
                        }
                    }
                }
                let when = resets_at.as_deref().map(|r| format!(" (resets {r})")).unwrap_or_default();
                Some(format!("{provider}:{model} hit its limit{when}: trying the next model"))
            }
            ErrorKind::NotEntitled => {
                self.mark_unusable(provider, model);
                Some(format!("{provider}:{model} is not on your plan: trying the next model"))
            }
            ErrorKind::Auth => {
                self.blocked.insert(provider, BlockReason::Auth);
                skip_provider(excluded);
                Some(format!("{provider}: {}. Trying the next model", self.auth_failure_hint(provider)))
            }
            ErrorKind::OutOfCredit => {
                skip_provider(excluded);
                self.refresh_balance(provider);
                Some(format!("{provider} has no credit left (top up the account, then /providers refresh): trying the next model"))
            }
            ErrorKind::PlanExcluded => {
                skip_provider(excluded);
                Some(format!("{provider}: your plan does not include it (upgrade the plan or log in with another account, then /providers refresh): trying the next model"))
            }
            ErrorKind::UnusableHere => {
                self.blocked.insert(provider, BlockReason::UnusableHere);
                skip_provider(excluded);
                Some(format!("{provider} {}: trying the next model", unusable_here_hint(provider)))
            }
            ErrorKind::Unsupported => {
                self.blocked.insert(provider, BlockReason::Unsupported);
                skip_provider(excluded);
                Some(format!("{provider} {}: trying the next model", unsupported_hint(provider)))
            }
            ErrorKind::Denied => {
                skip_provider(excluded);
                Some(format!("{provider} refused access on {model}: skipping {provider} for this turn"))
            }
            ErrorKind::Blocked(by) => {
                skip_provider(excluded);
                Some(format!("{provider} couldn't do it ({}): trying another provider", by.label()))
            }
            ErrorKind::Network => {
                skip_provider(excluded);
                Some(format!("{provider} cannot serve this turn (network or server error): trying another provider"))
            }
            ErrorKind::Stalled | ErrorKind::Empty | ErrorKind::Other => {
                let what = match err.kind { ErrorKind::Stalled => "stopped answering", ErrorKind::Empty => "gave an empty answer", _ => "failed" };
                if excluded.iter().filter(|(failed_provider, _)| *failed_provider == provider).count() >= 2 {
                    skip_provider(excluded);
                    return Some(format!("{provider} {what} on {model} too: skipping {provider} for this turn"));
                }
                Some(format!("{provider}:{model} {what}: trying the next model"))
            }
            ErrorKind::ToolDenied | ErrorKind::FolderGone => None,
        }
    }
}
