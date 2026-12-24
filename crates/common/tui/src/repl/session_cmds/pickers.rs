//! The setting sheets: what `/model`, `/effort`, `/orchestrate` and `/thinking` show when
//! asked without an argument (`/mode` and `/profile` are in `repl::team_cmds`). Each opens under a bright titled rule
//! ([`look::menu_top`]), lists the choices in groups with the current one marked
//! ([`look::list_row`]), puts its detail below a dashed rule and ends with the commands
//! that change it, written as text (they are typed, not pressed). Each is a [`Picker`]: on the
//! full screen the person chooses with ↑↓ and ⏎, which runs the same command typed.

use crate::render::look::{self, Look, Role};
use crate::render::display_width;
use crate::repl::session::Repl;
use kael_catalog::domain::model_table as catalog;
use kael_catalog::domain::model_table::{Billing, Tier};
use kael_orchestration::domain::orchestration_gate::GateSettings;
use kael_routing::domain::decide::Pin;
use kael_shared::domain::wording::human_count;
use kael_shared::ProviderId;
use kael_turn::domain::effort::EffortSetting;
use kael_turn::domain::team_choice::Grilling;

pub(in crate::repl) use crate::render::picker::{Choice, Picker};
pub(in crate::repl) use crate::render::sheet::{sheet_width, Group, Sheet, SheetRow as Row, Tone};
use crate::render::width::pad_to_width as pad;

/// A setting sheet as text: airy, at the sheet width, every row cut to fit.
pub(in crate::repl) fn render(sheet: Sheet, width: usize, lk: &Look) -> String {
    crate::render::sheet::page(&Sheet { airy: true, ..sheet }, width, lk)
}

/// A percentage as the ten-dot meter and the number: `●●●●○○○○○○  42% 5h`.
fn plan_meter(pct: u8, window: Option<&str>, lk: &Look) -> String {
    let window = window.map(|w| format!(" {w}")).unwrap_or_default();
    format!("{}  {}{}", look::meter(pct, lk), lk.secondary(&format!("{pct:>3}%")), lk.secondary(&window))
}



/// One model as `/model` lists it.
pub(in crate::repl) struct ModelFacts {
    pub spec: &'static catalog::ModelSpec,
    pub usable: bool,
}

/// One provider's models and how much of its plan is used.
pub(in crate::repl) struct ProviderFacts {
    pub provider: ProviderId,
    pub plan_used: Option<f64>,
    /// The short name of the window `plan_used` is from (`5h`, `week`), when known.
    pub plan_window: Option<String>,
    /// The subscription's tier as the probe found it (`max 5x`, `pro`), when known.
    pub plan: Option<String>,
    pub models: Vec<ModelFacts>,
}

fn model_about(spec: &catalog::ModelSpec) -> String {
    let mut about = format!("{} · {}", spec.tier.word(), human_count(spec.context_tokens));
    if spec.very_hard_only {
        about.push_str(" · very hard only");
    }
    match spec.billing {
        Billing::Credits => about.push_str(" · credits"),
        Billing::PerToken | Billing::Subscription => {}
    }
    about
}

/// What pinning `pin` means, below the dashed rule.
fn pin_detail(pin: &Pin, providers: &[ProviderFacts]) -> String {
    match pin {
        Pin::Auto => "Each turn goes to the model that suits it, from the plans you can use.".to_string(),
        Pin::Provider(p) => format!("Any {p} model: the best one for each turn is chosen."),
        Pin::Model(p, id) => match providers.iter().flat_map(|f| &f.models).find(|m| m.spec.provider == *p && m.spec.id == id) {
            Some(m) if m.usable => format!("Every turn goes to {id} ({p}), context up to {}.", human_count(m.spec.context_tokens)),
            Some(_) => format!("Every turn goes to {id} ({p}); it is not usable right now."),
            None => format!("Every turn goes to {id} ({p})."),
        },
    }
}

/// `/model`: auto, then each provider's models under its name, the plan meter on the
/// group's first row, the pin's meaning below the dashed rule. Choosing one runs
/// `/model <provider>:<model>`.
pub(in crate::repl) fn model_picker(pin: &Pin, providers: &[ProviderFacts], lk: &Look) -> Picker {
    let about_w = providers.iter().flat_map(|p| &p.models).map(|m| display_width(&model_about(m.spec))).max().unwrap_or(0) + 2;
    let choice = |to: Pin, name: &str, about: String| {
        let detail = vec![pin_detail(&to, providers)];
        Choice::new(name, about, *pin == to).runs(format!("/model {to}")).detail(detail)
    };
    let mut choices = vec![choice(Pin::Auto, "auto", "the router picks per turn".into())];
    for p in providers {
        let paid = p.models.iter().all(|m| m.spec.billing == Billing::PerToken);
        let label = match (&p.plan, paid) {
            (_, true) => format!("{} · paid per token", p.provider),
            (Some(plan), false) => format!("{} · {plan}", p.provider),
            (None, false) => p.provider.to_string(),
        };
        for (i, m) in p.models.iter().enumerate() {
            let about = model_about(m.spec);
            let meter = p.plan_used.filter(|_| i == 0).map(|u| plan_meter((u * 100.0).round().clamp(0.0, 100.0) as u8, p.plan_window.as_deref(), lk));
            let about = match meter {
                Some(meter) => format!("{}{meter}", pad(&about, about_w)),
                None => about,
            };
            let to = Pin::Model(p.provider, m.spec.id.to_string());
            choices.push(choice(to, m.spec.id, about).group(label.clone()).tone(if m.usable { Tone::Plain } else { Tone::Off }));
        }
    }
    Picker {
        title: "model".into(),
        right: format!("now {pin}"),
        placeholder: Some("type to filter".into()),
        choices,
        empty: "no model matches".into(),
        detail: vec![pin_detail(pin, providers)],
        enter: "use".into(),
        esc: "close".into(),
        printed_keys: keys(&[("/model auto", "router picks"), ("/model <provider>", "any of its models"), ("/model <provider>:<model>", "this one")]),
        ..Picker::default()
    }
}

/// `/model` printed: the picker's sheet.
#[cfg(test)]
pub(in crate::repl) fn model_sheet(pin: &Pin, providers: &[ProviderFacts], width: usize, lk: &Look) -> String {
    model_picker(pin, providers, lk).printed(width, lk)
}

/// Owned key hints for a picker's printed sheet.
pub(in crate::repl) fn keys(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, d)| ((*k).to_string(), (*d).to_string())).collect()
}

/// The choices of an on/off setting, each running `/<command> on|off`.
fn on_off(command: &str, on: bool, on_about: String, off_about: &str) -> Vec<Choice> {
    vec![Choice::new("on", on_about, on).runs(format!("/{command} on")), Choice::new("off", off_about, !on).runs(format!("/{command} off"))]
}


/// `/effort`: the five settings, the levels as three-dot meters, and what the setting does
/// per provider (`detail`, the effort screen's own lines) below the dashed rule.
pub(in crate::repl) fn effort_picker(setting: EffortSetting, detail: &str, lk: &Look) -> Picker {
    use kael_backend::Effort;
    let level = |n: usize, about: &str| format!("{}  {about}", look::dots(n, 3, Role::Ink, lk));
    let choice = |name: &str, about: String, to: EffortSetting| Choice::new(name, about, setting == to).runs(format!("/effort {name}"));
    let choices = vec![
        choice("default", "each CLI's own setting".into(), EffortSetting::Default),
        choice("auto", "follows the work: quick edits low, hard bugs high".into(), EffortSetting::Auto),
        choice("low", level(1, "fast, cheap"), EffortSetting::Fixed(Effort::Low)),
        choice("medium", level(2, ""), EffortSetting::Fixed(Effort::Medium)),
        choice("high", level(3, "slow, thorough"), EffortSetting::Fixed(Effort::High)),
    ];
    Picker {
        title: "effort".into(),
        right: "/effort".into(),
        choices,
        detail: detail.lines().map(|l| l.strip_prefix("  ").unwrap_or(l).to_string()).collect(),
        enter: "use".into(),
        esc: "keep".into(),
        numbers: true,
        printed_keys: keys(&[("/effort <setting>", "set it")]),
        ..Picker::default()
    }
}

/// `/effort` printed.
pub(in crate::repl) fn effort_sheet(setting: EffortSetting, detail: &str, width: usize, lk: &Look) -> String {
    effort_picker(setting, detail, lk).printed(width, lk)
}


/// What `/orchestrate` shows besides on or off.
pub(in crate::repl) struct OrchestrateFacts {
    pub on: bool,
    pub gate: GateSettings,
    /// The top models that could plan now.
    pub planners: Vec<&'static str>,
}

/// `/orchestrate`: on (with the cutoff as a dot meter) or off, then who plans and how
/// workers land their work.
pub(in crate::repl) fn orchestrate_picker(f: &OrchestrateFacts, width: usize, lk: &Look) -> Picker {
    let w = sheet_width(width);
    let cutoff = f.gate.cutoff;
    let line = format!(
        "team when a request scores over {} {}",
        look::dots((cutoff * 10.0).round() as usize, 10, Role::Ink, lk),
        lk.ink(&format!("{cutoff:.2}"))
    );
    let mut planner = vec![
        look::section("planner", "", w, lk),
        String::new(),
        lk.secondary("a top model: the turn's own when it can take the delegate tool"),
    ];
    planner.push(lk.secondary(if f.gate.require_top {
        "a multi-part request on an everyday route stays with one model"
    } else {
        "a multi-part request on an everyday route gets a top planner"
    }));
    if !f.planners.is_empty() {
        planner.push(lk.ink(&f.planners.join(" · ")));
    }
    let workers = [
        look::section("workers", "", w, lk),
        String::new(),
        lk.secondary("each works in its own worktree"),
        lk.secondary("work whose tests pass lands on its own"),
        lk.secondary("JEV_AUTO_MERGE=0 sends every result to review"),
    ];
    Picker {
        title: "orchestrate".into(),
        right: "/orchestrate".into(),
        choices: on_off("orchestrate", f.on, line, "one model per turn, never a team"),
        note: vec!["JEV_ORCH_TRIGGER_P moves the line · lower means teams more often".into()],
        blocks: vec![planner.join("\n"), workers.join("\n")],
        detail: vec![lk.faint("Kept for the next session.")],
        enter: "use".into(),
        esc: "keep".into(),
        printed_keys: keys(&[("/orchestrate on", "teams when it pays"), ("/orchestrate off", "never")]),
        ..Picker::default()
    }
}

/// `/orchestrate` printed.
#[cfg(test)]
pub(in crate::repl) fn orchestrate_sheet(f: &OrchestrateFacts, width: usize, lk: &Look) -> String {
    orchestrate_picker(f, width, lk).printed(width, lk)
}


/// What each choice of `/settings grilling` does, as a sentence.
pub(in crate::repl) fn grilling_about(g: Grilling) -> &'static str {
    match g {
        Grilling::Ask => "Kael asks you when workers get a risky job.",
        Grilling::Always => "Kael has risky work grilled without asking.",
        Grilling::Never => "Risky work merges once its tests pass.",
    }
}

/// `/settings grilling`: what happens to risky work before it merges.
pub(in crate::repl) fn grilling_picker(now: Grilling, lk: &Look) -> Picker {
    let choices = Grilling::ALL.into_iter().map(|g| Choice::new(g.as_str(), grilling_about(g), g == now).runs(format!("/settings grilling {}", g.as_str()))).collect();
    Picker {
        title: "grilling".into(),
        right: "/settings grilling".into(),
        choices,
        note: vec!["Grilling: another worker looks for what is wrong with a".into(), "worker's code, and that is fixed before it merges.".into()],
        detail: vec![lk.faint("Kept for the next session."), lk.faint("\"grill this\" or \"no grilling\" in a message wins for that message.")],
        enter: "use".into(),
        esc: "keep".into(),
        printed_keys: keys(&[("/settings grilling ask", "ask me"), ("/settings grilling always", "always"), ("/settings grilling never", "never")]),
        ..Picker::default()
    }
}

/// `/thinking`: whether the model's whole reasoning is printed.
pub(in crate::repl) fn thinking_picker(on: bool, lk: &Look) -> Picker {
    Picker {
        title: "thinking".into(),
        right: "/thinking".into(),
        choices: on_off("thinking", on, "print the model's whole reasoning".into(), "its latest line on the working row, one trace line after"),
        detail: vec![lk.faint("Kept for the next session.")],
        enter: "use".into(),
        esc: "keep".into(),
        printed_keys: keys(&[("/thinking on", "show"), ("/thinking off", "fold")]),
        ..Picker::default()
    }
}

/// `/thinking` printed.
#[cfg(test)]
pub(in crate::repl) fn thinking_sheet(on: bool, width: usize, lk: &Look) -> String {
    thinking_picker(on, lk).printed(width, lk)
}


impl Repl {
    /// The look for command output.
    pub(in crate::repl) fn sheet_look(&self) -> Look {
        Look::new(self.out_style())
    }

    /// Offer `picker`: chosen from on the full screen, printed (at the console's width)
    /// everywhere else.
    pub(in crate::repl) fn offer(&self, picker: Picker) {
        let text = picker.printed(self.console.width(), &self.sheet_look());
        self.pick_out(picker, &text);
    }

    /// `/model` with no argument.
    pub(in crate::repl) fn show_model(&self) {
        let usable = self.engine.runtime.usable(self.now());
        let providers: Vec<ProviderFacts> = kael_shared::ALL_PROVIDERS
            .into_iter()
            .map(|p| ProviderFacts {
                provider: p,
                plan_used: self.engine.runtime.plan_utilization(p),
                plan_window: self.engine.runtime.plan_usage(p).map(|u| crate::render::summary::window_name(&u.window)),
                plan: self.engine.runtime.avail.iter().find(|a| a.provider == p).and_then(|a| a.plan.clone()).filter(|t| !t.trim().is_empty()),
                models: catalog::models().iter().filter(|m| m.provider == p).map(|m| ModelFacts { spec: m, usable: usable.contains(m) }).collect(),
            })
            .collect();
        self.offer(model_picker(self.engine.pin(), &providers, &self.sheet_look()));
    }

    /// `/effort` with no argument: the setting around the effort screen's own lines.
    pub(in crate::repl) fn show_effort(&self, detail: &str) {
        self.offer(effort_picker(self.engine.effort(), detail, &self.sheet_look()));
    }

    /// `/effort` with an argument, once set: the sheet, printed or over the screen.
    pub(in crate::repl) fn effort_sheet(&self, detail: &str) -> String {
        effort_sheet(self.engine.effort(), detail, self.console.width(), &self.sheet_look())
    }

    /// `/orchestrate` with no argument.
    pub(in crate::repl) fn show_orchestrate(&self) {
        let gate = self.engine.gate();
        let usable = self.engine.runtime.usable(self.now());
        let planners = catalog::models().iter().filter(|m| m.tier == Tier::Top && usable.contains(m)).map(|m| m.id).collect();
        let facts = OrchestrateFacts { on: self.engine.orchestrate(), gate, planners };
        self.offer(orchestrate_picker(&facts, self.console.width(), &self.sheet_look()));
    }

    /// `/settings grilling` with no argument.
    pub(in crate::repl) fn show_grilling(&self) {
        self.offer(grilling_picker(self.engine.grilling(), &self.sheet_look()));
    }

    /// `/thinking` with no argument.
    pub(in crate::repl) fn show_thinking(&self) {
        self.offer(thinking_picker(self.console.show_thinking(), &self.sheet_look()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn spec(id: &str) -> &'static catalog::ModelSpec {
        catalog::models().iter().find(|m| m.id == id).unwrap()
    }

    #[test]
    fn model_sheet_groups_providers_and_marks_the_pin() {
        let providers = vec![
            ProviderFacts {
                provider: ProviderId::Claude,
                plan_used: Some(0.42),
                plan_window: Some("5h".into()),
                plan: Some("max 5x".into()),
                models: vec![ModelFacts { spec: spec("claude-opus-5-5"), usable: true }, ModelFacts { spec: spec("claude-sonnet-5-5"), usable: true }],
            },
            ProviderFacts { provider: ProviderId::DeepSeek, plan_used: None, plan_window: None, plan: None, models: vec![ModelFacts { spec: spec("deepseek-v4-pro"), usable: false }] },
        ];
        let pin = Pin::Model(ProviderId::Claude, "claude-opus-5-5".into());
        let text = model_sheet(&pin, &providers, 90, &plain());
        let expected = "\
━━ MODEL ──────────────────────────────────────────── now claude:claude-opus-5-5

  auto               the router picks per turn

CLAUDE · MAX 5X
▸ claude-opus-5-5    top · 1M       ●●●●○○○○○○   42% 5h
  claude-sonnet-5-5  everyday · 1M

DEEPSEEK · PAID PER TOKEN
  deepseek-v4-pro    top · 1M
┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
Every turn goes to claude-opus-5-5 (claude), context up to 1M.

/model auto router picks   /model <provider> any of its models";
        assert_eq!(text, expected);
        assert!(text.lines().all(|l| display_width(l) <= crate::render::sheet::SHEET_MAX));
    }

    #[test]
    fn choosing_a_model_runs_the_command_typing_it_would_and_says_what_it_means() {
        use crate::render::picker::{PickAction, PickKey};
        let providers = vec![ProviderFacts { provider: ProviderId::Claude, plan_used: None, plan_window: None, plan: None, models: vec![ModelFacts { spec: spec("claude-opus-5-5"), usable: true }] }];
        let p = model_picker(&Pin::Auto, &providers, &plain());
        assert!(p.choices[0].current && p.placeholder.is_some(), "auto is now, and the long list filters");
        assert_eq!(p.choices[1].action(PickKey::Enter), Some(&PickAction::Run("/model claude:claude-opus-5-5".into())));
        assert_eq!(p.choices[1].detail, ["Every turn goes to claude-opus-5-5 (claude), context up to 1M."]);
        assert_eq!(p.choices[1].group.as_deref(), Some("claude"));
    }

    #[test]
    fn model_sheet_paints_the_meter_and_fades_what_cannot_run() {
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let providers = vec![ProviderFacts { provider: ProviderId::Codex, plan_used: Some(0.18), plan_window: None, plan: None, models: vec![ModelFacts { spec: spec("gpt-6.1-sol"), usable: false }] }];
        let text = model_sheet(&Pin::Auto, &providers, 80, &lk);
        assert!(text.contains("\x1b[38;2;138;132;120m"), "faint row: {text:?}");
        assert!(strip_ansi(&text).contains("▸ auto"));
        assert!(strip_ansi(&text).contains("18%"));
    }

    #[test]
    fn effort_sheet_shows_levels_as_dots_and_keeps_the_screen_below() {
        let text = effort_sheet(EffortSetting::Auto, "  effort: auto\n    claude    light 2K", 60, &plain());
        let expected = "\
━━ EFFORT ────────────────────────────────────────── /effort

  default  each CLI's own setting
▸ auto     follows the work: quick edits low, hard bugs high
  low      ●○○  fast, cheap
  medium   ●●○
  high     ●●●  slow, thorough
┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
effort: auto
  claude    light 2K

/effort <setting> set it";
        assert_eq!(text, expected);
    }

    #[test]
    fn orchestrate_sheet_draws_the_cutoff_and_the_team() {
        let facts = OrchestrateFacts { on: true, gate: GateSettings::default(), planners: vec!["claude-opus-5-5", "gpt-6.1-sol"] };
        let text = orchestrate_sheet(&facts, 72, &plain());
        let expected = "\
━━ ORCHESTRATE ──────────────────────────────────────────── /orchestrate

▸ on   team when a request scores over ●●●●●●○○○○ 0.60
  off  one model per turn, never a team
       JEV_ORCH_TRIGGER_P moves the line · lower means teams more often

PLANNER ────────────────────────────────────────────────────────────────

a top model: the turn's own when it can take the delegate tool
a multi-part request on an everyday route stays with one model
claude-opus-5-5 · gpt-6.1-sol

WORKERS ────────────────────────────────────────────────────────────────

each works in its own worktree
work whose tests pass lands on its own
JEV_AUTO_MERGE=0 sends every result to review
┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
Kept for the next session.

/orchestrate on teams when it pays   /orchestrate off never";
        assert_eq!(text, expected);
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let painted = orchestrate_sheet(&facts, 72, &lk);
        assert_eq!(painted.matches("\x1b[38;2;74;72;68m○○○○").count(), 1, "four empty dots after six filled");
    }

    #[test]
    fn thinking_sheet_marks_the_setting_and_fits_narrow_terminals() {
        let text = thinking_sheet(false, 24, &plain());
        assert!(text.lines().all(|l| display_width(l) <= 24), "{text}");
        assert!(text.contains("▸ off"), "{text}");
        assert!(text.starts_with("━━ THINKING ─"), "{text}");
    }
}
