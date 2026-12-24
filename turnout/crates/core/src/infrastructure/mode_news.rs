//! What another program picks as the mode of a chat that is open here too. Both save the mode
//! with the chat at once, so what is saved is the pick made last. One that has the AI ask as much
//! as before, or more, counts here at once: taken out of Full auto in the terminal, a chat must
//! not go on running commands here. One that lets it do more takes a pick here.

use crate::domain::session::Mode;

/// What this window knows of the mode its chat is saved in.
#[derive(Debug, Default)]
pub struct ModeNews {
    /// The mode it was saved in when last looked at, or saved in here.
    seen: Option<Mode>,
    /// The mode the chat was taken out of by a pick elsewhere: the window may not have heard yet,
    /// and send a message in it.
    left: Option<Mode>,
}

impl ModeNews {
    /// The news of a chat that opens in `mode`.
    pub fn opened_in(mode: Mode) -> Self {
        Self {
            seen: Some(mode),
            left: None,
        }
    }

    /// The person picked a mode here, and the chat is saved in it now if it is `saved`.
    pub fn picked_here(&mut self, saved: Option<Mode>) {
        self.seen = saved.or(self.seen);
        self.left = None;
    }

    /// The chat is saved in `saved` and is in `now` here: the mode to take over, picked elsewhere.
    pub fn look(&mut self, saved: Mode, now: Mode) -> Option<Mode> {
        let news = self.seen.replace(saved).is_some_and(|seen| seen != saved);
        if !news || saved == now || !saved.asks_as_much_as(now) {
            return None;
        }
        self.left = Some(now);
        Some(saved)
    }

    /// The mode of a message the window sends in `sent`, with the chat in `now` here.
    pub fn sends_in(&self, sent: Mode, now: Mode) -> Mode {
        if self.left == Some(sent) {
            now
        } else {
            sent
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stricter_pick_elsewhere_counts_once_and_a_message_on_its_way_goes_in_it() {
        let mut news = ModeNews::opened_in(Mode::Auto);
        assert_eq!(news.look(Mode::Auto, Mode::Auto), None);
        assert_eq!(news.look(Mode::Ask, Mode::Auto), Some(Mode::Ask));
        assert_eq!(news.sends_in(Mode::Auto, Mode::Ask), Mode::Ask, "the window hadn't heard");
        assert_eq!(news.look(Mode::Ask, Mode::Ask), None);
        news.picked_here(Some(Mode::Auto));
        assert_eq!(news.sends_in(Mode::Auto, Mode::Auto), Mode::Auto, "picked again here");
        assert_eq!(news.look(Mode::Auto, Mode::Auto), None);
        assert_eq!(news.look(Mode::Ask, Mode::Auto), Some(Mode::Ask), "picked there again");
    }

    #[test]
    fn a_looser_pick_elsewhere_never_counts_and_plan_and_ask_go_both_ways() {
        let mut news = ModeNews::opened_in(Mode::Ask);
        assert_eq!(news.look(Mode::Auto, Mode::Ask), None);
        assert_eq!(news.look(Mode::Edit, Mode::Ask), None);
        assert_eq!(news.look(Mode::Plan, Mode::Ask), Some(Mode::Plan));
        assert_eq!(news.look(Mode::Ask, Mode::Plan), Some(Mode::Ask));
    }

    #[test]
    fn a_pick_that_couldnt_be_saved_makes_no_news_of_what_was_saved_before() {
        let mut news = ModeNews::opened_in(Mode::Ask);
        news.picked_here(None);
        assert_eq!(news.look(Mode::Ask, Mode::Auto), None);
    }

    #[test]
    fn what_a_chat_is_first_saved_in_is_no_news() {
        let mut news = ModeNews::default();
        assert_eq!(news.look(Mode::Ask, Mode::Auto), None);
    }
}
