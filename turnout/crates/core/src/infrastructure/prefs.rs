//! The mode, model pick, effort and orchestration that carry over to the next session, kept in
//! the same files as jev-code's, so a choice made in the terminal is Turnout's next default and
//! the other way round.

use std::path::Path;

use engine::prefs::{Flag, Saved};
use kael_embed as engine;

use crate::application::Steer;
use crate::domain::session::{Check, Effort, Mode, Pick};

/// What the last session in either program left, as the window's controls. Where nothing was
/// kept: ask, auto routing, automatic effort, orchestration on, reasoning closed, checks auto.
pub fn load(state: &Path) -> Steer {
    from_saved(&Saved::load(state))
}

/// Keep `steer` for the next session in either program. A file that can't be written keeps
/// the old choice; the window still uses the new one. Returns whether all of it was written.
pub fn keep(state: &Path, steer: &Steer) -> bool {
    let done = [
        engine::prefs::save_mode_with(&engine::prefs::SystemHost, state, mode(steer.mode)),
        engine::prefs::save_pin(state, &pin(&steer.pick)),
        engine::prefs::save_effort(state, effort(steer.effort)),
        engine::prefs::save_flag(state, Flag::Orchestrate, steer.orchestrate),
        engine::prefs::save_flag(state, Flag::Thinking, steer.reasoning),
        engine::prefs::save_verify(state, &verify(&steer.check)),
    ];
    done.iter().all(Result::is_ok)
}

/// `steer` as [`load`] reads it once it's kept: the files' own words may say a little less.
pub fn as_kept(steer: &Steer) -> Steer {
    from_saved(&Saved {
        mode: Some(mode(steer.mode)),
        pin: engine::Pin::parse(&pin(&steer.pick).to_string()).ok(),
        effort: Some(effort(steer.effort)),
        orchestrate: Some(steer.orchestrate),
        thinking: Some(steer.reasoning),
        verify: engine::prefs::VerifyMode::parse(verify(&steer.check).as_str()).ok(),
        ..Saved::default()
    })
}

/// The engine's `/verify` setting for `check`.
pub fn verify(check: &Check) -> engine::prefs::VerifyMode {
    match check {
        Check::Off => engine::prefs::VerifyMode::Off,
        Check::Auto => engine::prefs::VerifyMode::Auto,
        Check::Command(c) => engine::prefs::VerifyMode::Command(c.clone()),
    }
}

fn from_saved(saved: &Saved) -> Steer {
    Steer {
        mode: match saved.mode {
            Some(engine::Mode::Ask) | None => Mode::Ask,
            Some(engine::Mode::Plan) => Mode::Plan,
            Some(engine::Mode::Auto) => Mode::Auto,
            Some(engine::Mode::Edit) => Mode::Edit,
        },
        pick: match &saved.pin {
            Some(engine::Pin::Provider(p)) => Pick::Provider(p.to_string()),
            Some(engine::Pin::Model(p, model)) => Pick::Model {
                provider: p.to_string(),
                model: model.clone(),
            },
            Some(engine::Pin::Auto) | None => Pick::Auto,
        },
        effort: match saved.effort {
            Some(engine::EffortSetting::Fixed(engine::Effort::Low)) => Effort::Low,
            Some(engine::EffortSetting::Fixed(engine::Effort::Medium)) => Effort::Medium,
            Some(engine::EffortSetting::Fixed(engine::Effort::High)) => Effort::High,
            Some(engine::EffortSetting::Auto | engine::EffortSetting::Default) | None => {
                Effort::Default
            }
        },
        orchestrate: saved.orchestrate.unwrap_or(true),
        reasoning: saved.thinking.unwrap_or(false),
        check: match &saved.verify {
            Some(engine::prefs::VerifyMode::Off) => Check::Off,
            Some(engine::prefs::VerifyMode::Command(c)) => Check::Command(c.clone()),
            Some(engine::prefs::VerifyMode::Auto) | None => Check::Auto,
        },
    }
}

fn mode(mode: Mode) -> engine::Mode {
    match mode {
        Mode::Ask => engine::Mode::Ask,
        Mode::Edit => engine::Mode::Edit,
        Mode::Plan => engine::Mode::Plan,
        Mode::Auto => engine::Mode::Auto,
    }
}

/// The engine's pin for `pick`; a provider jev-code doesn't know routes automatically.
pub fn pin(pick: &Pick) -> engine::Pin {
    match pick {
        Pick::Auto => engine::Pin::Auto,
        Pick::Provider(p) => p.parse().map_or(engine::Pin::Auto, engine::Pin::Provider),
        Pick::Model { provider, model } => provider
            .parse()
            .map_or(engine::Pin::Auto, |p| engine::Pin::Model(p, model.clone())),
    }
}

/// The engine's effort for the window's: "Default" is jev-code's default, automatic effort.
pub fn effort(effort: Effort) -> engine::EffortSetting {
    match effort {
        Effort::Default => engine::EffortSetting::Auto,
        Effort::Low => engine::EffortSetting::Fixed(engine::Effort::Low),
        Effort::Medium => engine::EffortSetting::Fixed(engine::Effort::Medium),
        Effort::High => engine::EffortSetting::Fixed(engine::Effort::High),
    }
}

/// The engine's mode for the window's.
pub fn engine_mode(m: Mode) -> engine::Mode {
    mode(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("turnout-prefs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn nothing_kept_starts_on_ask() {
        let d = dir("none");
        assert_eq!(
            load(&d),
            Steer {
                mode: Mode::Ask,
                pick: Pick::Auto,
                effort: Effort::Default,
                orchestrate: true,
                reasoning: false,
                check: Check::Auto,
            }
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_turnout_keeps_is_what_jev_code_reads_and_back() {
        let d = dir("both");
        let steer = Steer {
            mode: Mode::Plan,
            pick: Pick::Model {
                provider: "codex".into(),
                model: "gpt-6.1-sol".into(),
            },
            effort: Effort::High,
            orchestrate: false,
            reasoning: true,
            check: Check::Off,
        };
        assert!(keep(&d, &steer));
        let saved = Saved::load(&d);
        assert_eq!(saved.mode, Some(engine::Mode::Plan));
        assert_eq!(saved.orchestrate, Some(false));
        assert_eq!(saved.thinking, Some(true));
        assert_eq!(saved.verify, Some(engine::prefs::VerifyMode::Off));
        assert_eq!(
            saved.effort,
            Some(engine::EffortSetting::Fixed(engine::Effort::High))
        );
        assert_eq!(
            saved.pin.map(|p| p.to_string()).as_deref(),
            Some("codex:gpt-6.1-sol")
        );
        assert_eq!(load(&d), steer);
        assert_eq!(as_kept(&steer), steer);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_choice_made_in_the_terminal_is_turnouts_next_default() {
        let d = dir("terminal");
        let _ = std::fs::write(d.join("model"), "claude");
        let _ = std::fs::write(d.join("effort"), "low");
        let _ = engine::prefs::save_mode_with(&engine::prefs::SystemHost, &d, engine::Mode::Auto);
        let steer = load(&d);
        assert_eq!(steer.mode, Mode::Auto);
        assert_eq!(steer.pick, Pick::Provider("claude".into()));
        assert_eq!(steer.effort, Effort::Low);
        let _ = std::fs::remove_dir_all(&d);
    }
}
