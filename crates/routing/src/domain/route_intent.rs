//! What routing obeys for one turn: what the person asked in this message and what they
//! asked earlier for the rest of the session.
//!
//! Precedence, strongest first: what this message asks for this turn, what the session
//! asks ("from now on", "never"), the `/model` pin, automatic routing. A ruled-out model is
//! never used while the ask holds, unless a stronger ask names it: "use opus" for one turn
//! runs Opus even when the session said "never use claude", and Sonnet stays ruled out.

use kael_catalog::domain::model_table::models;
use kael_shared::ProviderId;

use crate::domain::decide::Pin;
use crate::domain::prompt_route::{named, runs, Asks, Avoided, PromptRoute};

/// How long an ask holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Turn,
    Session,
}

/// What the person asked for the rest of the session, until they hand routing back. Kept
/// in memory only: a restart forgets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionAsks(Asks);

impl SessionAsks {
    pub fn asks(&self) -> &Asks {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Forget every ask; `true` when there was one.
    pub fn clear(&mut self) -> bool {
        !std::mem::take(&mut self.0).is_empty()
    }

    /// Take in what a message asks for the session. The later word wins: a new avoid drops
    /// a want it rules out, and a new want drops the avoids about it (an avoid of its whole
    /// provider stays, and the want is let through it). `true` when the message handed
    /// routing back and that dropped an ask.
    pub fn take(&mut self, read: &PromptRoute) -> bool {
        let cleared = read.clears && self.clear();
        for avoid in &read.lasting.avoid {
            if self.0.want.as_ref().is_some_and(|want| avoid.covers_pin(want)) {
                self.0.want = None;
            }
            self.0.avoid.retain(|a| a != avoid);
            self.0.avoid.push(avoid.clone());
        }
        if let Some(want) = &read.lasting.want {
            let broader = |a: &Avoided| matches!((a, want), (Avoided::Provider(p), Pin::Model(q, _)) if p == q);
            self.0.avoid.retain(|a| !a.covers_pin(want) || broader(a) || read.lasting.avoid.contains(a));
            self.0.want = Some(want.clone());
        }
        cleared
    }

    /// For `/model asks`: `use codex · avoid claude, opus`.
    pub fn describe(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(want) = &self.0.want {
            parts.push(format!("use {}", named(want)));
        }
        if !self.0.avoid.is_empty() {
            parts.push(format!("avoid {}", list(&self.0.avoid, ", ")));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

fn list(avoid: &[Avoided], separator: &str) -> String {
    avoid.iter().map(Avoided::to_string).collect::<Vec<_>>().join(separator)
}

/// What routing obeys for one turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteIntent {
    turn: Asks,
    session: Asks,
    unclear: Vec<Pin>,
    cleared: bool,
    /// The target this very message names, and for how long.
    named: Option<(Pin, Span)>,
}

impl RouteIntent {
    /// This message's asks over the session's (which already took in this message's own
    /// lasting asks). `cleared` says the message dropped what the session asked.
    pub fn new(read: PromptRoute, session: &SessionAsks, cleared: bool) -> Self {
        let lasting = read.lasting.want.clone().map(|pin| (pin, Span::Session));
        let named = read.turn.want.clone().map(|pin| (pin, Span::Turn)).or(lasting);
        Self { turn: read.turn, session: session.asks().clone(), unclear: read.unclear, cleared, named }
    }

    /// A turn without a message of its own: the session's asks alone.
    pub fn standing(session: &SessionAsks) -> Self {
        Self { session: session.asks().clone(), ..Self::default() }
    }

    /// What this message itself rules out, as words that [`RouteIntent::avoiding_too`] reads
    /// back: for work it starts that goes on in a later turn.
    pub fn turn_avoids(&self) -> Vec<String> {
        self.turn.avoid.iter().map(Avoided::word).collect()
    }

    /// Which of an earlier message's `words` ([`RouteIntent::turn_avoids`]) the target that this
    /// message names goes against, for the later word wins. Work that is not what the message is
    /// about (`lasting_only`) follows only a target named for the turns to come.
    pub fn overrules(&self, words: &[String], lasting_only: bool) -> Vec<String> {
        let named = self.named.as_ref().filter(|(_, span)| !lasting_only || *span == Span::Session);
        let Some((want, _)) = named else { return Vec::new() };
        words.iter().filter(|w| Avoided::from_word(w).is_some_and(|a| a.covers_pin(want))).cloned().collect()
    }

    /// The person picked `pin` with `/model` while this message's turn runs: the later word wins
    /// over what the message asked for that turn alone.
    pub fn follow(&mut self, pin: &Pin) {
        self.turn.want = None;
        self.turn.avoid.retain(|a| !a.covers_pin(pin));
        self.named = None;
    }

    /// The person dropped what the session asked (`/model asks clear`) while this turn runs.
    pub fn forget_session(&mut self) {
        self.session = Asks::default();
    }

    /// These asks, and what an earlier message ruled out for the work this turn goes on with
    /// ([`RouteIntent::turn_avoids`]).
    pub fn avoiding_too(mut self, words: &[String]) -> Self {
        for avoid in words.iter().filter_map(|w| Avoided::from_word(w)) {
            if !self.turn.avoid.contains(&avoid) {
                self.turn.avoid.push(avoid);
            }
        }
        self
    }

    /// A message read on its own, with no session around it (kael-claude's gateway): what it
    /// asks for later turns holds for this one too.
    pub fn of_message(read: PromptRoute) -> Self {
        let mut session = SessionAsks::default();
        session.take(&read);
        Self::new(read, &session, false)
    }

    pub fn is_empty(&self) -> bool {
        self.turn.is_empty() && self.session.is_empty() && self.unclear.is_empty() && !self.cleared
    }

    /// The target asked for and how long it holds: this message's, else the session's
    /// unless this message rules it out.
    pub fn want(&self) -> Option<(&Pin, Span)> {
        if let Some(want) = &self.turn.want {
            return Some((want, Span::Turn));
        }
        self.session.want.as_ref().filter(|w| !self.turn.avoid.iter().any(|a| a.covers_pin(w))).map(|w| (w, Span::Session))
    }

    /// Whether this model may not be used this turn.
    pub fn rules_out(&self, provider: ProviderId, id: &str) -> bool {
        if self.turn.rules_out(provider, id) {
            return true;
        }
        let let_through = |want: &Option<Pin>| want.as_ref().is_some_and(|w| runs(w, provider, id));
        self.session.rules_out(provider, id) && !let_through(&self.turn.want) && !let_through(&self.session.want)
    }

    /// Whether anything is ruled out.
    pub fn avoids(&self) -> bool {
        !self.turn.avoid.is_empty() || !self.session.avoid.is_empty()
    }

    /// Every catalog model this turn may not use, as `provider:model`, for workers that pick
    /// their own models.
    pub fn ruled_out_models(&self) -> Vec<String> {
        models().iter().filter(|m| self.rules_out(m.provider, m.id)).map(|m| format!("{}:{}", m.provider, m.id)).collect()
    }

    /// The pin this turn runs under instead of `standing` (the `/model` or team pin), when
    /// the asks change it: the target asked for, or automatic routing when the standing pin
    /// is ruled out. Asking for the provider of a pinned model keeps that model.
    pub fn replaces(&self, standing: &Pin) -> Option<Pin> {
        if let Some((want, _)) = self.want() {
            let kept = matches!((want, standing), (Pin::Provider(p), Pin::Model(q, id)) if p == q && !self.rules_out(*q, id));
            return (!kept).then(|| want.clone());
        }
        let ruled_out = match standing {
            Pin::Auto => false,
            Pin::Provider(p) => crate::domain::prompt_route::every_model_of(*p).all(|id| self.rules_out(*p, id)),
            Pin::Model(p, id) => self.rules_out(*p, id),
        };
        ruled_out.then_some(Pin::Auto)
    }

    /// For the route line, when the target asked for runs the turn: `using codex as you
    /// asked`, `only claude, as you asked (this session)`.
    pub fn want_clause(&self) -> Option<String> {
        let (want, span) = self.want()?;
        let asks = self.asks(span);
        let only = asks.avoid.iter().any(|a| matches!(a, Avoided::AllBut(pin) if pin == want));
        Some(if only {
            format!("only {}, as you asked{}", named(want), suffix(span))
        } else {
            format!("using {} as you asked{}", named(want), suffix(span))
        })
    }

    /// For the route line: `not using claude, as you asked (this session)`, one clause per
    /// span. "Only" asks are said by [`RouteIntent::want_clause`].
    pub fn avoid_clauses(&self) -> Vec<String> {
        [Span::Turn, Span::Session]
            .into_iter()
            .filter_map(|span| {
                let shown: Vec<Avoided> = self.asks(span).avoid.iter().filter(|a| !matches!(a, Avoided::AllBut(_))).cloned().collect();
                (!shown.is_empty()).then(|| format!("not using {}, as you asked{}", list(&shown, " or "), suffix(span)))
            })
            .collect()
    }

    /// For the route line, when the message handed routing back.
    pub fn cleared_clause(&self) -> Option<String> {
        self.cleared.then(|| "back to automatic routing, as you asked".to_string())
    }

    /// When the message named several targets at once.
    pub fn unclear_clause(&self) -> Option<String> {
        (!self.unclear.is_empty())
            .then(|| format!("your message names several ({}), so none is taken", self.unclear.iter().map(named).collect::<Vec<_>>().join(", ")))
    }

    /// Every clause for the route line when the asks were followed as they are.
    pub fn clauses(&self) -> Vec<String> {
        self.cleared_clause().into_iter().chain(self.want_clause()).chain(self.avoid_clauses()).collect()
    }

    /// What was ruled out, in a sentence: `you asked not to use claude (this session)`.
    pub fn avoid_summary(&self) -> Option<String> {
        let parts: Vec<String> = [Span::Turn, Span::Session]
            .into_iter()
            .filter(|span| !self.asks(*span).avoid.is_empty())
            .map(|span| format!("{}{}", list(&self.asks(span).avoid, " or "), suffix(span)))
            .collect();
        (!parts.is_empty()).then(|| format!("you asked not to use {}", parts.join(", and ")))
    }

    fn asks(&self, span: Span) -> &Asks {
        match span {
            Span::Turn => &self.turn,
            Span::Session => &self.session,
        }
    }
}

fn suffix(span: Span) -> &'static str {
    match span {
        Span::Turn => "",
        Span::Session => " (this session)",
    }
}

#[cfg(test)]
mod tests;
