//! The mode, model pick, effort and orchestration that carry over to the next session, kept in
//! the same files as jev-code's, so a choice made in the terminal is Turnout's next default and
//! the other way round.

use std::path::Path;

use engine::prefs::{Flag, Saved};
use kael_embed as engine;

use crate::application::{Steer, SteerPart};
use crate::domain::limit::Limit;
use crate::domain::session::{Check, Effort, Mode, Pick};

/// What the last session in either program left, as the window's controls. Where nothing was
/// kept: ask, auto routing, automatic effort, orchestration on, reasoning closed, checks auto.
pub fn load(state: &Path) -> Steer {
    from_saved(&Saved::load(state))
}

/// Keep `choice` of `steer` for the next session in either program, and nothing else. A file that
/// can't be written keeps the old choice; the window still uses the new one. Returns whether it
/// was written.
pub fn keep(state: &Path, steer: &Steer, choice: SteerPart) -> bool {
    match choice {
        SteerPart::Mode => {
            engine::prefs::save_mode_with(&engine::prefs::SystemHost, state, mode(steer.mode))
        }
        SteerPart::Model => engine::prefs::save_pin(state, &pin(&steer.pick)),
        SteerPart::Effort => engine::prefs::save_effort(state, effort(steer.effort)),
        SteerPart::Helpers => engine::prefs::save_flag(state, Flag::Orchestrate, steer.orchestrate),
        SteerPart::Reasoning => engine::prefs::save_flag(state, Flag::Thinking, steer.reasoning),
        SteerPart::Check => engine::prefs::save_verify(state, &verify(&steer.check)),
    }
    .is_ok()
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

/// What a new chat starts with where nothing was ever picked.
pub fn standard() -> Steer {
    from_saved(&Saved::default())
}

fn from_saved(saved: &Saved) -> Steer {
    Steer {
        mode: saved.mode.map_or(Mode::Ask, window_mode),
        pick: saved.pin.as_ref().map_or(Pick::Auto, pick),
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

/// The pick that `name` stands for, typed as the terminal's `/model` takes it: "codex",
/// "claude:claude-opus-5-5", "opus", "auto".
pub fn named_pick(name: &str) -> Option<Pick> {
    engine::Pin::parse(name).ok().map(|pin| pick(&pin))
}

/// What is picked under the engine's `pin`.
pub fn pick(pin: &engine::Pin) -> Pick {
    match pin {
        engine::Pin::Auto => Pick::Auto,
        engine::Pin::Provider(p) => Pick::Provider(p.to_string()),
        engine::Pin::Model(p, model) => Pick::Model { provider: p.to_string(), model: model.clone() },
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

/// The window's mode for the engine's.
pub fn window_mode(mode: engine::Mode) -> Mode {
    match mode {
        engine::Mode::Ask => Mode::Ask,
        engine::Mode::Edit => Mode::Edit,
        engine::Mode::Plan => Mode::Plan,
        engine::Mode::Auto => Mode::Auto,
    }
}

/// The most `project` allows, from the file its team shares; `None` when it sets no limit.
pub fn limit(project: &Path) -> Option<Limit> {
    let most = |profile: engine::limit::Profile| window_mode(profile.mode());
    let (most, broken) = match engine::limit::Team::load_cap(project) {
        Ok(cap) => (most(cap?), None),
        Err(engine::limit::TeamError(why, _)) => (Mode::Plan, Some(why)),
    };
    let file = engine::limit::path_in(project);
    let file = file.strip_prefix(project).unwrap_or(&file).display().to_string();
    Some(Limit { most, file, broken })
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
    fn a_projects_limit_is_the_terminals_and_a_broken_file_lifts_nothing() {
        let d = dir("limit");
        assert_eq!(limit(&d), None);
        let _ = std::fs::create_dir_all(d.join(".kael"));
        let says = |text: &str| {
            let _ = std::fs::write(d.join(".kael/team.json"), text);
            limit(&d).map(|l| (l.most, l.broken.is_some()))
        };
        assert_eq!(says("{}"), None);
        let most = [("locked", Mode::Plan), ("careful", Mode::Ask), ("standard", Mode::Edit), ("trusted", Mode::Auto)];
        for (profile, mode) in most {
            assert_eq!(says(&format!(r#"{{"max_profile":"{profile}"}}"#)), Some((mode, false)));
        }
        assert_eq!(says(r#"{"max_profile":"careful",}"#), Some((Mode::Plan, true)));
        assert_eq!(limit(&d).map(|l| l.file), Some(".kael/team.json".replace('/', std::path::MAIN_SEPARATOR_STR)));
        let _ = std::fs::remove_dir_all(&d);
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
        for choice in ALL {
            assert!(keep(&d, &steer, choice));
        }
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

    const ALL: [SteerPart; 6] = [
        SteerPart::Mode,
        SteerPart::Model,
        SteerPart::Effort,
        SteerPart::Helpers,
        SteerPart::Reasoning,
        SteerPart::Check,
    ];

    #[test]
    fn a_choice_leaves_the_others_as_the_terminal_has_them() {
        let d = dir("one");
        let terminal = Steer {
            mode: Mode::Edit,
            pick: Pick::Provider("claude".into()),
            effort: Effort::Medium,
            orchestrate: false,
            reasoning: true,
            check: Check::Command("npm test".into()),
        };
        for choice in ALL {
            assert!(keep(&d, &terminal, choice));
        }
        let old_chat = Steer { mode: Mode::Plan, ..Steer::default() };
        for choice in ALL {
            let mut now = load(&d);
            assert!(keep(&d, &old_chat, choice));
            now.take(choice, &old_chat);
            assert_eq!(load(&d), now, "{choice:?}");
            assert!(keep(&d, &terminal, choice));
            assert_eq!(load(&d), terminal, "{choice:?}");
        }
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
