//! Choices that carry over to the next `kael`: what the person set with `/mode`,
//! `/model`, `/effort`, `/verify`, `/agents`, `/provider`, `/thinking` and `/panel` (or Shift-Tab)
//! stays set. One small file each in the state folder, replaced whole so a crash never leaves
//! half a word; a missing or unreadable file is no choice at all, and the environment or the
//! default decides.

use std::path::Path;

use kael_approval::domain::mode::Mode;
use kael_approval::infrastructure::mode_store;
use kael_routing::domain::decide::Pin;
use kael_turn::domain::effort::EffortSetting;
use kael_turn::domain::team_choice::Grilling;
use kael_turn::domain::verify_mode::VerifyMode;

const MODEL_FILE: &str = "model";
const EFFORT_FILE: &str = "effort";
const VERIFY_FILE: &str = "verify";
const PANEL_FILE: &str = "panel";
const GRILLING_FILE: &str = "grilling";
const UNCENSORED_MODEL_FILE: &str = "uncensored-model";

/// An on/off setting that is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    /// `/agents on|off`.
    Orchestrate,
    /// `/provider auto|off`: whether the router picks among providers.
    Routing,
    /// `/thinking on|off`: print the model's reasoning.
    Thinking,
    /// `/tools minimal|detail`: fold tool calls into one row per run (minimal) or show every call.
    Tools,
    /// `/guard on|off`: auto mode's guardrail (`off` by default).
    AutoGuard,
}

impl Flag {
    fn file(self) -> &'static str {
        match self {
            Flag::Orchestrate => "orchestrate",
            Flag::Routing => "routing",
            Flag::Thinking => "thinking",
            Flag::Tools => "tools",
            Flag::AutoGuard => "auto-guard",
        }
    }
}

fn read_trimmed(state_dir: &Path, file: &str) -> Option<String> {
    Some(std::fs::read_to_string(state_dir.join(file)).ok()?.trim().to_string())
}

fn write_pref(state_dir: &Path, file: &str, value: &str) -> std::io::Result<()> {
    kael_shared::infrastructure::private_file::write_atomic(&state_dir.join(file), value)
}

/// The kept value of `flag`, when there is one.
pub fn load_flag(state_dir: &Path, flag: Flag) -> Option<bool> {
    match read_trimmed(state_dir, flag.file())?.as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Keep `flag` for the next session.
pub fn save_flag(state_dir: &Path, flag: Flag, on: bool) -> std::io::Result<()> {
    write_pref(state_dir, flag.file(), if on { "on" } else { "off" })
}

/// The kept model pin (`/model`), when there is one.
pub fn load_pin(state_dir: &Path) -> Option<Pin> {
    read_trimmed(state_dir, MODEL_FILE).and_then(|s| Pin::parse(&s).ok())
}

/// Keep the model pin for the next session.
pub fn save_pin(state_dir: &Path, pin: &Pin) -> std::io::Result<()> {
    write_pref(state_dir, MODEL_FILE, &pin.to_string())
}

/// The kept reasoning effort (`/effort`), when there is one.
pub fn load_effort(state_dir: &Path) -> Option<EffortSetting> {
    read_trimmed(state_dir, EFFORT_FILE).and_then(|s| s.parse().ok())
}

/// Keep the reasoning effort for the next session.
pub fn save_effort(state_dir: &Path, effort: EffortSetting) -> std::io::Result<()> {
    write_pref(state_dir, EFFORT_FILE, &effort.to_string())
}

/// The kept verification mode (`/verify`), when there is one.
pub fn load_verify(state_dir: &Path) -> Option<VerifyMode> {
    read_trimmed(state_dir, VERIFY_FILE).and_then(|s| VerifyMode::parse(&s).ok())
}

/// Keep the verification mode for the next session.
pub fn save_verify(state_dir: &Path, mode: &VerifyMode) -> std::io::Result<()> {
    write_pref(state_dir, VERIFY_FILE, mode.as_str())
}

/// The kept uncensored model (`/settings uncensored <model>`), when one was picked and is still
/// offered; `auto` and anything else leave the pick to the router.
pub fn load_uncensored_model(state_dir: &Path) -> Option<&'static kael_catalog::domain::model_table::ModelSpec> {
    read_trimmed(state_dir, UNCENSORED_MODEL_FILE).and_then(|id| kael_catalog::domain::uncensored::find(&id))
}

/// Keep the uncensored model for the next session.
pub fn save_uncensored_model(state_dir: &Path, id: &str) -> std::io::Result<()> {
    write_pref(state_dir, UNCENSORED_MODEL_FILE, id)
}

/// What is done with risky work (`/settings grilling`), when it was picked.
pub fn load_grilling(state_dir: &Path) -> Option<Grilling> {
    read_trimmed(state_dir, GRILLING_FILE).and_then(|s| Grilling::parse(&s))
}

/// Keep what is done with risky work for the next session.
pub fn save_grilling(state_dir: &Path, grilling: Grilling) -> std::io::Result<()> {
    write_pref(state_dir, GRILLING_FILE, grilling.as_str())
}

/// The kept side panel (`/panel`), when one was picked; the built-in panel is no choice.
pub fn load_panel(state_dir: &Path) -> Option<String> {
    read_trimmed(state_dir, PANEL_FILE).filter(|name| crate::app::panel_mod::found::valid_name(name))
}

/// Keep the side panel for the next session; `None` keeps the built-in one.
pub fn save_panel(state_dir: &Path, name: Option<&str>) -> std::io::Result<()> {
    write_pref(state_dir, PANEL_FILE, name.unwrap_or("default"))
}

/// Everything the last session left, read once at start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Saved {
    pub mode: Option<Mode>,
    pub orchestrate: Option<bool>,
    pub routing: Option<bool>,
    pub thinking: Option<bool>,
    pub tools: Option<bool>,
    pub auto_guard: Option<bool>,
    /// The model `/settings uncensored` last picked.
    pub uncensored_model: Option<&'static kael_catalog::domain::model_table::ModelSpec>,
    pub pin: Option<Pin>,
    pub effort: Option<EffortSetting>,
    pub verify: Option<VerifyMode>,
    pub grilling: Option<Grilling>,
}

/// What a session at the terminal leaves in the state folder (a one-shot run leaves neither).
const USED: [&str; 2] = ["history", crate::views::status_facts::startup::FIRST_RUN_MARKER];

/// The mode of the first session on this machine: ask, kept like a picked one. A person who used
/// Kael before and never picked a mode stays in the one they have been in, edit.
fn first_mode(state_dir: &Path) -> Option<Mode> {
    if USED.iter().any(|file| state_dir.join(file).exists()) {
        return None;
    }
    let _ = kael_approval::application::mode_store::save(&kael_shared::infrastructure::system_host::SystemHost, state_dir, Mode::Ask);
    Some(Mode::Ask)
}

impl Saved {
    pub fn load(state_dir: &Path) -> Self {
        Self {
            mode: mode_store::load_saved(state_dir).or_else(|| first_mode(state_dir)),
            orchestrate: load_flag(state_dir, Flag::Orchestrate),
            routing: load_flag(state_dir, Flag::Routing),
            thinking: load_flag(state_dir, Flag::Thinking),
            tools: load_flag(state_dir, Flag::Tools),
            auto_guard: load_flag(state_dir, Flag::AutoGuard),
            uncensored_model: {
                kael_providers::infrastructure::uncensored_catalog::list_kept_catalogs(state_dir);
                load_uncensored_model(state_dir)
            },
            pin: load_pin(state_dir),
            effort: load_effort(state_dir),
            verify: load_verify(state_dir),
            grilling: load_grilling(state_dir),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::Effort;
    use kael_shared::ProviderId;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("jev-prefs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_kept_panel_survives_and_the_built_in_one_is_no_choice() {
        let d = dir("panel");
        assert_eq!(load_panel(&d), None);
        save_panel(&d, Some("team")).unwrap();
        assert_eq!(load_panel(&d).as_deref(), Some("team"));
        save_panel(&d, None).unwrap();
        assert_eq!(load_panel(&d), None);
        std::fs::write(d.join("panel"), "../../etc").unwrap();
        assert_eq!(load_panel(&d), None, "a name that is not a panel's is no choice");
    }

    #[test]
    fn what_is_done_with_risky_work_is_kept() {
        let d = dir("grilling");
        assert_eq!(Saved::load(&d).grilling, None);
        save_grilling(&d, Grilling::Always).unwrap();
        assert_eq!(Saved::load(&d).grilling, Some(Grilling::Always));
        std::fs::write(d.join(GRILLING_FILE), "sometimes").unwrap();
        assert_eq!(load_grilling(&d), None, "an unknown word is no choice");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_uncensored_model_is_kept() {
        let d = dir("uncensored");
        assert_eq!(load_uncensored_model(&d), None);
        save_uncensored_model(&d, "nanogpt/z-ai/glm-5.3-uncensored").unwrap();
        assert_eq!(Saved::load(&d).uncensored_model.map(|m| m.id), Some("nanogpt/z-ai/glm-5.3-uncensored"));
        save_uncensored_model(&d, "nanogpt/gone").unwrap();
        assert_eq!(load_uncensored_model(&d), None, "a model no longer offered is no choice");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_kept_flag_survives_and_a_bad_file_is_no_choice() {
        let d = dir("flags");
        for flag in [Flag::Orchestrate, Flag::Routing, Flag::Thinking, Flag::Tools, Flag::AutoGuard] {
            assert_eq!(load_flag(&d, flag), None);
            save_flag(&d, flag, false).unwrap();
            assert_eq!(load_flag(&d, flag), Some(false));
            save_flag(&d, flag, true).unwrap();
            assert_eq!(load_flag(&d, flag), Some(true));
        }
        save_flag(&d, Flag::Routing, false).unwrap();
        save_flag(&d, Flag::Thinking, false).unwrap();
        assert_eq!(load_flag(&d, Flag::Orchestrate), Some(true));
        assert_eq!(load_flag(&d, Flag::Thinking), Some(false));
        std::fs::write(d.join("orchestrate"), "maybe").unwrap();
        assert_eq!(load_flag(&d, Flag::Orchestrate), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pin_effort_and_verify_survive_and_bad_values_are_ignored() {
        let d = dir("settings");
        assert_eq!(load_pin(&d), None);
        for pin in [Pin::Auto, Pin::Provider(ProviderId::Codex), Pin::Model(ProviderId::Claude, "claude-sonnet-5-5".into())] {
            save_pin(&d, &pin).unwrap();
            assert_eq!(load_pin(&d), Some(pin));
        }
        std::fs::write(d.join(MODEL_FILE), "nosuch:model").unwrap();
        assert_eq!(load_pin(&d), None);

        assert_eq!(load_effort(&d), None);
        for eff in [EffortSetting::Default, EffortSetting::Auto, EffortSetting::Fixed(Effort::High)] {
            save_effort(&d, eff).unwrap();
            assert_eq!(load_effort(&d), Some(eff));
        }
        std::fs::write(d.join(EFFORT_FILE), "extreme").unwrap();
        assert_eq!(load_effort(&d), None);

        assert_eq!(load_verify(&d), None);
        for v in [VerifyMode::Off, VerifyMode::Auto, VerifyMode::Command("cargo test".into())] {
            save_verify(&d, &v).unwrap();
            assert_eq!(load_verify(&d), Some(v));
        }
        std::fs::write(d.join(VERIFY_FILE), "   ").unwrap();
        assert_eq!(load_verify(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_person_starts_in_ask_and_someone_who_used_kael_before_stays_where_they_were() {
        for used in USED {
            let d = dir(&format!("used-{}", used.trim_start_matches('.')));
            std::fs::write(d.join(used), "").unwrap();
            assert_eq!(Saved::load(&d).mode, None, "{used}");
        }
        let new = dir("new-person");
        assert_eq!(Saved::load(&new).mode, Some(Mode::Ask));
        std::fs::write(new.join("history"), "hi").unwrap();
        assert_eq!(Saved::load(&new).mode, Some(Mode::Ask), "their second session too");
        kael_approval::application::mode_store::save(&kael_shared::infrastructure::system_host::SystemHost, &new, Mode::Auto).unwrap();
        assert_eq!(Saved::load(&new).mode, Some(Mode::Auto));
    }

    #[test]
    fn everything_the_last_session_left_is_read_together() {
        let d = dir("saved");
        std::fs::write(d.join("history"), "").unwrap();
        assert_eq!(Saved::load(&d), Saved::default());
        kael_approval::application::mode_store::save(&kael_shared::infrastructure::system_host::SystemHost, &d, Mode::Plan).unwrap();
        save_flag(&d, Flag::Orchestrate, false).unwrap();
        save_flag(&d, Flag::Thinking, true).unwrap();
        save_flag(&d, Flag::Tools, true).unwrap();
        save_pin(&d, &Pin::Provider(ProviderId::Codex)).unwrap();
        save_effort(&d, EffortSetting::Fixed(Effort::High)).unwrap();
        save_verify(&d, &VerifyMode::Auto).unwrap();
        assert_eq!(
            Saved::load(&d),
            Saved {
                mode: Some(Mode::Plan),
                orchestrate: Some(false),
                routing: None,
                thinking: Some(true),
                tools: Some(true),
                auto_guard: None,
                uncensored_model: None,
                pin: Some(Pin::Provider(ProviderId::Codex)),
                effort: Some(EffortSetting::Fixed(Effort::High)),
                verify: Some(VerifyMode::Auto),
                grilling: None,
            }
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
