//! The routing trial's setting and the state one session keeps of it.
//!
//! `JEV_TRIAL` names the person's usual model (`claude:sonnet-…`, `codex`, `sonnet`): with it
//! set, the first turn of every session draws a side of the trial at random, and the person
//! never chooses. The control side pins that model for the session; the treatment side routes
//! automatically. `off` or no value runs no trial. The facts each turn records are in
//! [`kael_shared::domain::trial`].

use kael_routing::domain::decide::Pin;
use kael_shared::domain::trial::{Arm, TrialFacts};
use kael_shared::ProviderId;

/// The setting that turns a trial on.
pub const SETTING: &str = "JEV_TRIAL";

/// A repository's own check for the trial: one line, the command that tells whether a turn's
/// changes work (`cargo test -q`). Without it the repository's turns are recorded as unmeasured.
pub const CHECK_FILE: &str = ".kael/trial-check";
/// [`CHECK_FILE`]'s name inside the project's folder, which is `.jev/` in a project from before
/// the rename.
pub const CHECK_NAME: &str = "trial-check";

/// What `JEV_TRIAL` says: no trial, or a trial whose control side pins this model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TrialSetting {
    #[default]
    Off,
    On { control: Pin },
}

impl TrialSetting {
    /// Read the setting's value. Unset, empty or `off` runs no trial; anything else must be a
    /// model or provider `/model` accepts, and not `auto`, which is the other side of the trial.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Ok(Self::Off) };
        if kael_shared::domain::switch::switched_off(Some(value)) {
            return Ok(Self::Off);
        }
        match Pin::parse(value)? {
            Pin::Auto => Err(format!("{SETTING} names your usual model (for example claude:sonnet or codex); auto is the other side of the trial")),
            control => Ok(Self::On { control }),
        }
    }

    pub fn control(&self) -> Option<&Pin> {
        match self {
            Self::Off => None,
            Self::On { control } => Some(control),
        }
    }
}

/// The trial as one session sees it.
#[derive(Debug, Clone, Default)]
pub struct TrialState {
    pub setting: TrialSetting,
    /// The side this session drew at its first turn; `None` until then, and outside a trial.
    pub arm: Option<Arm>,
    /// Shared by every turn of the session; 0 until the draw.
    pub session: u64,
    /// The pin in force is the one the draw set (the person has not used `/model` since).
    pub own_pin: bool,
    /// The repository's trial check, read at the draw.
    pub check: Option<String>,
    /// Who answered the session's last answered turn.
    pub last_provider: Option<ProviderId>,
    /// What the last turn recorded.
    pub last: TrialFacts,
    /// Why the setting could not be read; the trial is then off.
    pub problem: Option<String>,
}

impl TrialState {
    pub fn new(setting: TrialSetting) -> Self {
        Self { setting, ..Self::default() }
    }

    /// The state the setting's value gives: off, with the reason, when it cannot be read.
    pub fn from_setting(value: Option<&str>) -> Self {
        match TrialSetting::parse(value) {
            Ok(setting) => Self::new(setting),
            Err(problem) => Self { problem: Some(problem), ..Self::default() },
        }
    }

    /// A new session draws again at its first turn and starts with no previous provider.
    pub fn new_session(&mut self) {
        self.arm = None;
        self.session = 0;
        self.own_pin = false;
        self.check = None;
        self.last_provider = None;
    }

    /// Whether the next turn has to draw a side first.
    pub fn needs_draw(&self) -> bool {
        self.setting.control().is_some() && self.arm.is_none()
    }

    /// The side `draw` gives and the pin it puts in place: the control model, or `auto`.
    pub fn take_draw(&mut self, draw: u64, session: u64) -> Option<Pin> {
        let control = self.setting.control()?.clone();
        let arm = Arm::from_draw(draw);
        self.arm = Some(arm);
        self.session = session.max(1);
        self.own_pin = true;
        Some(if arm == Arm::Control { control } else { Pin::Auto })
    }

    /// Whether `answered` (the provider that answered a turn) differs from the last answered
    /// turn's, remembering it for the next.
    pub fn switched_to(&mut self, answered: Option<ProviderId>) -> bool {
        let Some(now) = answered else { return false };
        self.last_provider.replace(now).is_some_and(|before| before != now)
    }

    /// The check line from the trial file's text: its first line that is not blank or a `#` note.
    pub fn check_from(text: &str) -> Option<String> {
        text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_reads_off_a_model_or_a_provider_and_refuses_auto_and_typos() {
        assert_eq!(TrialSetting::parse(None), Ok(TrialSetting::Off));
        assert_eq!(TrialSetting::parse(Some("  ")), Ok(TrialSetting::Off));
        assert_eq!(TrialSetting::parse(Some("off")), Ok(TrialSetting::Off));
        assert_eq!(TrialSetting::parse(Some("codex")), Ok(TrialSetting::On { control: Pin::Provider(ProviderId::Codex) }));
        assert!(matches!(TrialSetting::parse(Some("sonnet")), Ok(TrialSetting::On { control: Pin::Model(ProviderId::Claude, _) })));
        assert!(TrialSetting::parse(Some("auto")).unwrap_err().contains("other side"));
        assert!(TrialSetting::parse(Some("claude:no-such-model")).is_err());
        assert!(TrialSetting::parse(Some("nobody")).is_err());
    }

    #[test]
    fn a_draw_pins_the_control_model_or_auto_and_holds_for_the_session() {
        let mut t = TrialState::new(TrialSetting::On { control: Pin::Provider(ProviderId::Codex) });
        assert!(t.needs_draw());
        assert_eq!(t.take_draw(0, 0), Some(Pin::Provider(ProviderId::Codex)));
        assert_eq!((t.arm, t.session, t.own_pin), (Some(Arm::Control), 1, true));
        assert!(!t.needs_draw());
        t.new_session();
        assert!(t.needs_draw());
        assert_eq!(t.take_draw(3, 42), Some(Pin::Auto));
        assert_eq!((t.arm, t.session), (Some(Arm::Treatment), 42));
    }

    #[test]
    fn a_setting_that_cannot_be_read_runs_no_trial_and_says_why() {
        let t = TrialState::from_setting(Some("claude:nope"));
        assert_eq!(t.setting, TrialSetting::Off);
        assert!(t.problem.is_some_and(|p| p.contains("nope")));
        assert!(TrialState::from_setting(Some("codex")).problem.is_none());
    }

    #[test]
    fn outside_a_trial_nothing_is_drawn() {
        let mut t = TrialState::default();
        assert!(!t.needs_draw());
        assert_eq!(t.take_draw(1, 1), None);
        assert_eq!(t.arm, None);
    }

    #[test]
    fn a_switch_is_a_different_provider_from_the_last_answered_turn() {
        let mut t = TrialState::default();
        assert!(!t.switched_to(Some(ProviderId::Claude)));
        assert!(!t.switched_to(None));
        assert!(!t.switched_to(Some(ProviderId::Claude)));
        assert!(t.switched_to(Some(ProviderId::Codex)));
        t.new_session();
        assert!(!t.switched_to(Some(ProviderId::Claude)));
    }

    #[test]
    fn the_check_is_the_first_real_line() {
        assert_eq!(TrialState::check_from("# the trial check\n\n  cargo test -q  \nignored"), Some("cargo test -q".into()));
        assert_eq!(TrialState::check_from("# nothing\n \n"), None);
        assert_eq!(TrialState::check_from(""), None);
    }
}
