//! `/providers` to choose from on the full screen: the same marks and columns as the printed
//! table ([`crate::render::provider_view`]), enter uses a ready provider (`/model <provider>`)
//! or shows how to fix one that is not (`/doctor`), `t` turns the selected one off or back on
//! (`/providers <name> off|on`), and `r` checks them all again (`/providers refresh`).

use kael_shared::domain::kbd::{cap, text};
use crate::render::look::{Look, Role};
use crate::render::picker::{Binding, Choice, PickAction, PickKey, Picker};
use crate::render::provider_view::{columns, readiness, row_mark, AvailRow};
use crate::render::sheet::Tone;
use crate::render::width::{display_width, pad_to_width};

/// The column heads, in the order of [`columns`].
const HEADS: [&str; 3] = ["cli", "login", "plan"];

/// The picker: one choice per provider, `notes` (readiness and override lines) under the rows.
pub fn providers_picker(rows: &[AvailRow], notes: Vec<String>, lk: &Look) -> Picker {
    let cols: Vec<[String; 3]> = rows.iter().map(columns).collect();
    let col_w: Vec<usize> = (0..3).map(|i| cols.iter().map(|c| display_width(&c[i])).chain([display_width(HEADS[i])]).max().unwrap_or(0)).collect();
    let line = |cells: [&str; 3], last: &str| {
        let mut s: String = cells.iter().zip(&col_w).map(|(c, w)| format!("{}  ", pad_to_width(c, *w))).collect();
        s.push_str(last);
        s
    };
    let names: Vec<String> = rows.iter().map(|r| format!("{} {}", row_mark(r).0, r.provider)).collect();
    let name_w = names.iter().map(|n| display_width(n)).max().unwrap_or(0) + 2;
    let choices = rows
        .iter()
        .zip(&cols)
        .zip(names)
        .map(|((r, c), name)| {
            let ready = r.usable();
            let mut state = readiness(r);
            if let Some(left) = r.cooldown.as_ref().filter(|_| !r.off) {
                state.push_str(&format!(" · cooling {left}"));
            }
            let tone = match row_mark(r).1 {
                Role::Decide => Tone::Decide,
                Role::Faint => Tone::Off,
                _ => Tone::Plain,
            };
            let (run, does) = if r.off {
                (switch_line(r), format!("{enter} turns {} back on", r.provider, enter = cap::ENTER))
            } else if ready {
                (format!("/model {}", r.provider), format!("{enter} pins {}: every turn goes to one of its models", r.provider, enter = cap::ENTER))
            } else {
                ("/doctor".to_string(), text!(cap::ENTER, " runs /doctor, which says how to fix it").to_string())
            };
            let toggle = if r.off { "t turns it back on" } else { "t turns it off: routing, the planner and workers leave it out" };
            let detail = vec![lk.ink(&format!("{} · {state}", r.provider)), lk.secondary(&does), lk.secondary(toggle)];
            Choice::new(name, line([&c[0], &c[1], &c[2]], &state), false)
                .tone(tone)
                .runs(run)
                .on(PickKey::Char('t'), PickAction::Run(switch_line(r)))
                .detail(detail)
        })
        .collect();
    let ready = rows.iter().filter(|r| r.usable()).count();
    Picker {
        title: "providers".into(),
        right: format!("{ready} of {} ready", rows.len()),
        about: Some(format!("{}{}", " ".repeat(2 + name_w), line(HEADS, "ready")).trim_end().to_string()),
        choices,
        blocks: if notes.is_empty() { Vec::new() } else { vec![notes.iter().map(|n| lk.faint(n)).collect::<Vec<_>>().join("\n")] },
        bindings: vec![
            Binding::hint(PickKey::Char('t'), "on/off"),
            Binding::does(PickKey::Char('r'), "refresh", PickAction::Run("/providers refresh".into())),
        ],
        enter: "use or fix".into(),
        esc: "close".into(),
        ..Picker::default()
    }
}

/// The line that flips a row's switch: `/providers codex off`, or `on` when it is off.
fn switch_line(r: &AvailRow) -> String {
    format!("/providers {} {}", r.provider, if r.off { "on" } else { "off" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::provider_view::ProviderStatus;
    use crate::input::picker::PickerState;
    use crate::render::{ColorDepth, Style};

    #[test]
    fn t_turns_the_selected_provider_off_and_a_provider_that_is_off_back_on() {
        let lk = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        let mut codex = AvailRow::new("codex", ProviderStatus::Ready);
        codex.off = true;
        let p = providers_picker(&[AvailRow::new("claude", ProviderStatus::Ready), codex], Vec::new(), &lk);
        assert_eq!(p.choices[0].action(PickKey::Char('t')), Some(&PickAction::Run("/providers claude off".into())));
        assert_eq!(p.choices[1].action(PickKey::Char('t')), Some(&PickAction::Run("/providers codex on".into())));
        assert_eq!(p.choices[1].action(PickKey::Enter), Some(&PickAction::Run("/providers codex on".into())));
        assert!(p.choices[1].name.starts_with("× codex"));
        assert!(p.choices[1].about.contains("off — /providers codex on"));
        assert_eq!(p.right, "1 of 2 ready");
    }

    #[test]
    fn a_ready_provider_is_used_and_one_that_is_not_goes_to_the_doctor() {
        let lk = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        let mut codex = AvailRow::new("codex", ProviderStatus::NotLoggedIn);
        codex.detail = "run codex login".into();
        let p = providers_picker(&[AvailRow::new("claude", ProviderStatus::Ready), codex], vec!["override: x".into()], &lk);
        assert_eq!(p.choices[0].action(PickKey::Enter), Some(&PickAction::Run("/model claude".into())));
        assert_eq!(p.choices[1].action(PickKey::Enter), Some(&PickAction::Run("/doctor".into())));
        assert_eq!(p.choices[1].tone, Tone::Decide);
        let rows = PickerState::new(p).rows(70, 30, &lk);
        assert_eq!(rows[0], format!("━━ PROVIDERS {} 1 of 2 ready", "─".repeat(44)));
        assert_eq!(rows[2], "            cli     login  plan  ready", "the heads sit over their columns: {rows:#?}");
        assert_eq!(rows[3], "▸ ● claude  claude  yes    —     ready");
        assert!(rows[4].starts_with("  ◌ codex   codex   no     —     not logged in"), "{rows:#?}");
        assert!(rows.iter().any(|r| r == "override: x"));
        assert_eq!(rows.last().unwrap(), "[enter] use or fix   [t] on/off   [r] refresh   [esc] close");
    }
}
