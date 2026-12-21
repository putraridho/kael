//! Scenarios: a side panel of your own, drawn by a program in your config folder.

use super::prelude::*;
use super::screen::on_screen;
use std::os::unix::fs::PermissionsExt;

pub(super) const SCENARIOS: &[Scenario] = &[scenario!(panel_lists_picks_draws_and_sets_aside_a_panel_of_your_own)];

const TEAM: &str = "#!/bin/sh\nIFS= read -r line\ncase \"$line\" in\n  *'\"version\":1'*) printf '\\033[1mMY TEAM\\033[0m from the snapshot\\n\\033[31mred row\\033]0;stolen-title\\007\\n' ;;\n  *) printf 'no snapshot\\n' ;;\nesac\n";
const BROKEN: &str = "#!/bin/sh\nprintf 'boom\\n' >&2\nexit 3\n";

fn write_panel(w: &World, name: &str, script: &str) -> R {
    let dir = std::path::Path::new(&w.home).join(".config/kael/panels").join(name);
    let made = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("panel.json"), format!("{{\"command\": [\"./panel.sh\"], \"about\": \"the {name} panel\"}}")))
        .and_then(|()| std::fs::write(dir.join("panel.sh"), script))
        .and_then(|()| std::fs::set_permissions(dir.join("panel.sh"), std::fs::Permissions::from_mode(0o755)));
    if let Err(e) = made {
        fail!("could not write the {name} panel: {e}");
    }
    Ok(())
}

fn panel_lists_picks_draws_and_sets_aside_a_panel_of_your_own(w: &World) -> R {
    write_panel(w, "team", TEAM)?;
    write_panel(w, "broken", BROKEN)?;
    let mut p = Pty::start(w, &[&w.repo], "panel-mod", Some(w.env(&[("JEV_INLINE", None)])), 130, 34)?;
    p.expect("ask anything", 15, "the input")?;
    on_screen(&mut p, "THIS TURN", 10, "the built-in panel before a pick")?;
    p.send("/panel\r")?;
    on_screen(&mut p, "○ team  the team panel", 10, "the panel list")?;
    p.send("/panel team\r")?;
    on_screen(&mut p, "MY TEAM from the snapshot", 10, "the lines the team panel printed")?;
    let shown = p.screen_tail();
    if shown.contains("THIS TURN") {
        fail!("the team panel takes the built-in panel's place:\n{shown}");
    }
    if p.printed().contains("stolen-title") || p.printed().contains("no snapshot") {
        fail!("the panel's title escape must be dropped and it must get the snapshot:\n{shown}");
    }
    p.send("/panel broken\r")?;
    on_screen(&mut p, "exited with 3: boom", 10, "the note that says why the broken panel failed")?;
    on_screen(&mut p, "THIS TURN", 5, "the built-in panel under the note")?;
    p.send("/panel default\r")?;
    on_screen(&mut p, "THIS TURN", 10, "the built-in panel again")?;
    let back = p.screen_tail();
    if back.contains("boom") || back.contains("MY TEAM") {
        fail!("going back to the built-in panel leaves no trace of the others:\n{back}");
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    Ok(())
}
