//! What the person can do about an AI that takes no turns, wherever the AIs are listed: turn it on
//! again, or sign in to it.

use gpui::{div, prelude::*, Context, Div, SharedString};
use turnout_core::application::{Command, Provider};
use turnout_core::domain::session::Pick;
use turnout_core::infrastructure::prefs::named_pick;

use crate::focus::Scrolls;
use crate::theme::Type;
use crate::ui::{Button, Kind};
use crate::window::Workspace;

/// A sign-in the person went off to do.
pub(crate) struct SigningIn {
    /// The id of the AI.
    pub(crate) id: String,
    /// How many times more it is asked as they come back: they may have left it.
    pub(crate) looks: u8,
}

impl Workspace {
    /// The button for what keeps `p` from taking turns, in the list called `list`; `None` when it
    /// takes them, or a button here can't change it.
    pub(crate) fn ai_help(
        &self,
        list: &'static str,
        p: &Provider,
        scroll: &impl Scrolls,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (id, name) = (p.id.clone(), p.name.clone());
        let button = |does: &'static str, says: String| {
            let id = SharedString::from(format!("{list}-{does}-{id}"));
            Button::new(id, does).kind(Kind::Secondary).tooltip(says).render(t)
        };
        let tab = SharedString::from(format!("{list}-help-tab-{id}"));
        let button = match p.sign_in {
            _ if p.off => {
                let id = id.clone();
                button("Turn on", format!("{name} takes turns again, here and in the terminal"))
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_ai(id.clone(), true, cx)))
            }
            Some(command) => {
                let ai = (id.clone(), name);
                button("Sign in", format!("Opens a terminal with {command}"))
                    .on_click(cx.listener(move |this, _, _, cx| this.sign_in(&ai, command, cx)))
            }
            None => return None,
        };
        // As high as the line it is in, so that the lines of the list stay as far apart.
        Some(div().flex_none().my(-t.len(4.0)).child(self.revealing(button, tab, scroll, cx)))
    }

    /// Under a list of AIs of which one needs a sign-in, a key or a program: asks them all again.
    pub(crate) fn look_again_button(
        &self,
        list: &'static str,
        scroll: &impl Scrolls,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.providers.iter().all(|p| p.set_up || p.off) {
            return None;
        }
        let says = match self.asking_ais {
            true if self.session.busy() => "Looks once the turn ends",
            true => "Looking\u{2026}",
            false => "Look again",
        };
        let button = Button::new(SharedString::from(format!("{list}-look-again")), says)
            .kind(Kind::Quiet)
            .disabled(self.asking_ais)
            .on_click(cx.listener(|this, _, _, cx| this.look_at_ais_again(cx)))
            .render(t);
        let tab = SharedString::from(format!("{list}-look-again-tab"));
        Some(div().flex().child(self.revealing(button, tab, scroll, cx)))
    }

    /// The id of the AI the person calls `name`, or why there is none.
    pub(crate) fn ai_called(&self, name: &str) -> Result<String, String> {
        match named_pick(name) {
            Some(Pick::Provider(id)) if self.providers.iter().any(|p| p.id == id) => Ok(id),
            _ => Err(format!("There\u{2019}s no AI called {name} here. /providers alone lists them.")),
        }
    }

    /// Has the AI `id` take turns or not. The engine says so once it is done, which may have to
    /// wait for the running turn.
    pub(crate) fn switch_ai(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        self.host.send(Command::Switch { provider: id.clone(), on });
        if self.session.busy() {
            self.notice = Some(format!("{} {} once the running turn ends.", self.ai_name(&id), if on { "turns on" } else { "turns off" }));
        }
        cx.notify();
    }

    /// What the AI with this id is called.
    pub(crate) fn ai_name(&self, id: &str) -> String {
        self.providers.iter().find(|p| p.id == id).map_or(id, |p| p.name.as_str()).to_owned()
    }

    /// The person is back in the window: asks the AI they went off to sign in to again.
    pub(crate) fn back_from_signing_in(&mut self, cx: &mut Context<Self>) {
        let Some(mut signing_in) = self.signing_in.take() else {
            return;
        };
        self.look_at_ais_again(cx);
        signing_in.looks -= 1;
        self.signing_in = Some(signing_in).filter(|s| s.looks > 0);
    }

    /// The AIs are `now` like this: the one signed in to needs no more looks.
    pub(crate) fn signed_in(&mut self, now: &[Provider]) {
        self.signing_in = self
            .signing_in
            .take()
            .filter(|s| now.iter().any(|p| p.id == s.id && p.sign_in.is_some()));
    }

    /// Opens a terminal that signs in to the AI with this id and name.
    fn sign_in(&mut self, (id, name): &(String, String), command: &'static str, cx: &mut Context<Self>) {
        const LOOKS: u8 = 5;
        match crate::elsewhere::stay_in_terminal(command) {
            Ok(()) => self.signing_in = Some(SigningIn { id: id.clone(), looks: LOOKS }),
            Err(e) => {
                self.notice = Some(format!("Couldn\u{2019}t open a terminal: {e}. To sign in to {name}, run {command} in one."));
            }
        }
        cx.notify();
    }

    /// Asks each AI again whether it can take turns, unless they are being asked.
    pub(crate) fn look_at_ais_again(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.asking_ais, true) {
            self.host.send(Command::LookAgain);
        }
        cx.notify();
    }
}
