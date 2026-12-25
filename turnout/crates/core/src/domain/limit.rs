//! The most a project lets the AI do without asking: the `max_profile` of the `.kael/team.json` a
//! team shares, which the terminal goes by too.

use super::session::Mode;

/// A project's limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limit {
    /// The mode that lets the AI do the most among the ones the project allows.
    pub most: Mode,
    /// The file that says so, as the project has it (".kael/team.json").
    pub file: String,
    /// Why the file can't be read, in words that the project can have a part in. A limit that can't
    /// be read must not lift itself, so then `most` is Plan.
    pub broken: Option<String>,
}

impl Limit {
    /// Whether the project allows `mode`.
    pub fn allows(&self, mode: Mode) -> bool {
        mode.leave() <= self.most.leave()
    }

    /// `mode`, or the most the project allows when that is less.
    pub fn held(&self, mode: Mode) -> Mode {
        if self.allows(mode) {
            mode
        } else {
            self.most
        }
    }

    /// Why a mode over the limit can't be picked, for the line under the modes.
    pub fn why(&self) -> String {
        match &self.broken {
            Some(_) => format!("{} can't be read", self.file),
            None => format!("This project allows no more than {}", self.most.label()),
        }
    }

    /// What the person is told when they pick a mode over the limit.
    pub fn refused(&self) -> String {
        match &self.broken {
            Some(_) => self.told(),
            None => format!("{} ({}).", self.why(), self.file),
        }
    }

    /// What the chat is told when the limit took it out of the mode it was in.
    pub fn told(&self) -> String {
        let (file, most) = (&self.file, self.most.label());
        match &self.broken {
            Some(_) => format!("{file} can't be read, so only {most} is allowed until it is fixed. Settings > Permissions says why."),
            None => format!("This project allows no more than {most} ({file}), so the chat is in {most}."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(most: Mode) -> Limit {
        Limit { most, file: ".kael/team.json".into(), broken: None }
    }

    #[test]
    fn a_limit_lowers_a_mode_and_never_raises_it() {
        let held = |most, mode| limit(most).held(mode);
        assert_eq!(held(Mode::Ask, Mode::Auto), Mode::Ask);
        assert_eq!(held(Mode::Ask, Mode::Edit), Mode::Ask);
        assert_eq!(held(Mode::Ask, Mode::Plan), Mode::Plan);
        assert_eq!(held(Mode::Edit, Mode::Auto), Mode::Edit);
        for mode in Mode::ALL {
            assert_eq!(held(Mode::Auto, mode), mode);
            assert_eq!(held(Mode::Plan, mode), Mode::Plan);
        }
    }

    #[test]
    fn a_limit_says_what_it_allows_and_a_broken_one_why() {
        assert_eq!(
            limit(Mode::Ask).told(),
            "This project allows no more than Ask (.kael/team.json), so the chat is in Ask."
        );
        let broken = Limit { broken: Some("expected value at line 1".into()), ..limit(Mode::Plan) };
        assert_eq!(broken.told(), ".kael/team.json can't be read, so only Plan is allowed until it is fixed. Settings > Permissions says why.");
        assert_eq!(broken.refused(), broken.told());
        assert_eq!(broken.why(), ".kael/team.json can't be read");
    }
}
