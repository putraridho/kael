//! Which providers the person turned off (`/providers <name> off`, or the Providers rows of
//! `/settings`). A provider that is off is left out of routing, orchestration and workers even
//! when its login or key works, until the person turns it back on. Every provider is on until
//! then, so a machine that never used the switch routes exactly as before.
//!
//! The switch is kept by name, not by [`ProviderId`], so a name this build does not know (a host
//! a newer or another build of Kael added) is kept as it was when the list is written back.

use std::collections::BTreeSet;

use kael_backend::ProviderId;

/// The providers that are off. Value object: change it with [`Switches::set`], which returns
/// whether anything changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Switches {
    off: BTreeSet<String>,
}

/// The stable name a provider is switched by: its `/providers` name (`antigravity` for Gemini).
fn key(name: &str) -> String {
    match name.parse::<ProviderId>() {
        Ok(p) => p.as_str().to_string(),
        Err(_) => name.trim().to_ascii_lowercase(),
    }
}

impl Switches {
    /// The saved list: one name per line; blank lines and `#` comments are skipped.
    pub fn parse(text: &str) -> Self {
        let off = text
            .lines()
            .map(|line| line.split('#').next().unwrap_or_default().trim())
            .filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .map(key)
            .collect();
        Self { off }
    }

    /// The text [`Switches::parse`] reads back.
    pub fn render(&self) -> String {
        let mut text = String::from("# Providers turned off in Kael (/providers <name> on turns one back on).\n");
        for name in &self.off {
            text.push_str(name);
            text.push('\n');
        }
        text
    }

    pub fn is_off(&self, provider: ProviderId) -> bool {
        self.off.contains(provider.as_str())
    }

    /// Turn `provider` on or off; `false` when it already was.
    pub fn set(&mut self, provider: ProviderId, on: bool) -> bool {
        let name = provider.as_str().to_string();
        if on {
            self.off.remove(&name)
        } else {
            self.off.insert(name)
        }
    }

    /// The names that are off, in order, including any this build does not know.
    pub fn off_names(&self) -> impl Iterator<Item = &str> {
        self.off.iter().map(String::as_str)
    }
}

/// What turning one provider off leaves: whether any provider that can run now stays on.
/// `ready` lists the providers that can run now, before the change.
pub fn leaves_none(switches: &Switches, ready: &[ProviderId], turning_off: ProviderId) -> bool {
    !ready.iter().any(|p| *p != turning_off && !switches.is_off(*p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProviderId::{Claude, Codex, Gemini, Grok};

    #[test]
    fn every_provider_is_on_until_turned_off() {
        let s = Switches::default();
        assert!(kael_shared::ALL_PROVIDERS.iter().all(|p| !s.is_off(*p)));
        assert_eq!(Switches::parse(""), s);
    }

    #[test]
    fn turning_off_and_on_says_whether_anything_changed() {
        let mut s = Switches::default();
        assert!(s.set(Codex, false));
        assert!(!s.set(Codex, false), "already off");
        assert!(s.is_off(Codex) && !s.is_off(Claude));
        assert!(s.set(Codex, true));
        assert!(!s.set(Codex, true), "already on");
        assert!(!s.is_off(Codex));
    }

    #[test]
    fn the_saved_list_reads_back_and_keeps_names_this_build_does_not_know() {
        let s = Switches::parse("# comment\ncodex\n\n  Gemini  # Antigravity's old name\nnanogpt\n../../etc\n");
        assert!(s.is_off(Codex) && s.is_off(Gemini) && !s.is_off(Grok));
        assert_eq!(s.off_names().collect::<Vec<_>>(), ["antigravity", "codex", "nanogpt"]);
        let mut again = Switches::parse(&s.render());
        assert_eq!(again, s);
        again.set(Codex, true);
        assert_eq!(again.off_names().collect::<Vec<_>>(), ["antigravity", "nanogpt"], "an unknown name survives a write");
    }

    #[test]
    fn turning_off_the_last_provider_that_can_run_is_noticed() {
        let mut s = Switches::default();
        assert!(!leaves_none(&s, &[Claude, Codex], Codex));
        s.set(Claude, false);
        assert!(leaves_none(&s, &[Claude, Codex], Codex));
        assert!(leaves_none(&Switches::default(), &[Codex], Codex));
        assert!(leaves_none(&Switches::default(), &[], Codex));
    }
}
