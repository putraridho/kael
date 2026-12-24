//! The chat open in the terminal too: who typed a turn, the turn running there with the
//! step it is on, and one line on how the two places share it.

use gpui::{div, prelude::*, Div};
use turnout_core::domain::elsewhere::{Place, RunningThere};

use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, Type};

/// "Typed in the terminal · 6:52 PM", above a message typed there.
pub fn typed_label(place: Place, asked_ms: u64, t: Type) -> Div {
    let when = crate::when::dated(asked_ms);
    div()
        .flex()
        .items_center()
        .gap(t.len(6.0))
        .text_size(t.small())
        .text_color(Palette::faint())
        .child(Icon::Terminal.view(t.icon(), Palette::faint()))
        .child(if when.is_empty() {
            format!("Typed {}", place.phrase())
        } else {
            format!("Typed {} · {when}", place.phrase())
        })
}

/// The turn running in the other program: what was sent there, and what it is doing now.
pub fn running_there(there: &RunningThere, t: Type) -> Div {
    let (verb, object) = there.activity();
    let mut now = div()
        .flex()
        .items_center()
        .gap(t.len(8.0))
        .text_color(Palette::text2())
        .child(div().size(t.len(6.0)).rounded_full().bg(Palette::text()))
        .child(format!("{} is {verb}", there.who()));
    if !object.is_empty() {
        now = now.child(
            div()
                .min_w_0()
                .truncate()
                .font_family(face::MONO)
                .text_size(t.mono())
                .text_color(Palette::text())
                .child(object.to_owned()),
        );
    }
    let mut col = div().flex().flex_col().gap(t.len(12.0));
    if !there.prompt.is_empty() {
        col = col.child(
            div()
                .flex()
                .flex_col()
                .items_end()
                .gap(t.len(6.0))
                .child(typed_label(there.place, there.started_ms, t))
                .child(
                    div()
                        .max_w(gpui::relative(0.8))
                        .px(t.len(14.0))
                        .py(t.len(8.0))
                        .rounded(Radius::PANEL)
                        .bg(Palette::surface())
                        .child(there.prompt.clone()),
                ),
        );
    }
    col.child(now)
}

/// One line on how the session is shared with the other program.
pub fn two_places(place: Place, t: Type) -> Div {
    div()
        .flex()
        .items_center()
        .gap(t.len(10.0))
        .px(t.len(16.0))
        .py(t.len(12.0))
        .rounded(Radius::CARD)
        .border_1()
        .border_color(Palette::line())
        .text_size(t.small())
        .child(Icon::Terminal.view(t.icon(), Palette::muted()))
        .child(
            div()
                .flex_none()
                .text_color(Palette::text2())
                .child("One chat, two places"),
        )
        .child(
            div()
                .min_w_0()
                .text_color(Palette::muted())
                .truncate()
                .child(format!(
                    "Turns show here and {}. A message waits while the other runs a turn.",
                    match place {
                        Place::Terminal => "in the terminal",
                        Place::Turnout => "in the other window",
                    }
                )),
        )
}

/// Opens a terminal window in `folder` running `kael -c`, which takes up the folder's latest
/// session.
pub fn open_terminal(folder: &str) -> Result<(), String> {
    run_in_terminal(folder, &["kael", "-c"])
}

/// Opens a terminal window running `command`, one that signs in to an AI, and leaves it open with
/// what that said.
pub fn sign_in_terminal(command: &'static str) -> Result<(), String> {
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
    let home = home.map_err(|_| "your home folder can't be found")?;
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        return run_in_terminal(&home, &command.split(' ').collect::<Vec<_>>());
    }
    // Here a terminal shuts with what it ran.
    run_in_terminal(&home, &["sh", "-c", &format!("{command}; exec \"${{SHELL:-sh}}\"")])
}

/// Opens a terminal window in `folder` running `command`. Uses `$TERMINAL` when set, then the
/// common terminals in turn.
fn run_in_terminal(folder: &str, command: &[&str]) -> Result<(), String> {
    use std::process::Command;
    let dir = std::path::Path::new(folder);
    if !dir.is_dir() {
        return Err(format!("{folder} isn't a folder"));
    }
    let spawned = if cfg!(target_os = "macos") {
        let quoted = format!("'{}'", folder.replace('\'', r"'\''"));
        let script = format!("cd {quoted} && {}", command.join(" "))
            .replace('\\', r"\\")
            .replace('"', "\\\"");
        Command::new("osascript")
            .args([
                "-e",
                &format!("tell application \"Terminal\" to do script \"{script}\""),
                "-e",
                "tell application \"Terminal\" to activate",
            ])
            .spawn()
    } else if cfg!(target_os = "windows") {
        let start = ["/C", "start", "", "/D", folder, "cmd", "/K"];
        plain(Command::new("cmd").args(start).args(command))
        .spawn()
    } else {
        let named = std::env::var("TERMINAL")
            .ok()
            .filter(|t| !t.trim().is_empty());
        let known: [(&str, &[&str]); 9] = [
            ("x-terminal-emulator", &["-e"]),
            ("gnome-terminal", &["--"]),
            ("konsole", &["-e"]),
            ("xfce4-terminal", &["-x"]),
            ("kitty", &[]),
            ("alacritty", &["-e"]),
            ("wezterm", &["start", "--"]),
            ("foot", &[]),
            ("xterm", &["-e"]),
        ];
        let pick = named
            .as_deref()
            .map(|n| (n, &["-e"][..]))
            .into_iter()
            .chain(known)
            .find(|(name, _)| on_path(name))
            .ok_or("no terminal found; set $TERMINAL to yours")?;
        plain(
            Command::new(pick.0)
                .args(pick.1)
                .args(command)
                .current_dir(dir),
        )
        .spawn()
    };
    spawned.map(|_| ()).map_err(|e| e.to_string())
}

/// `command` without what this program's environment has from the settings files.
fn plain(command: &mut std::process::Command) -> &mut std::process::Command {
    for name in turnout_core::infrastructure::engine::names_from_settings_files() {
        command.env_remove(name);
    }
    command
}

/// Whether `name` is a program on `$PATH`.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|p| p.join(name).is_file()))
}
