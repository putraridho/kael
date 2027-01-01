//! Custom commands and recipes.

use super::*;

const ECHO_PROMPT: &str = "printf 'FIN:%s\\n' \"$(printf '%s' \"$FAKE_PROMPT\" | tr '\\n' ' ')\"";

fn write_ext(r: &Rig, rel: &str, text: &str) {
    let path = r.dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test]
async fn a_custom_command_runs_its_prompt_with_the_arguments() {
    let mut r = rig("custom-cmd", ECHO_PROMPT);
    write_ext(&r, ".jev/commands/shout.md", "---\ndescription: Shout\n---\nSHOUT about $ARGUMENTS now");
    assert_eq!(run(&mut r, "/shout the parser").await, Flow::Continue);
    assert!(r.out.text().contains("SHOUT about the parser now"), "{}", r.out.text());
    assert_eq!(r.repl.log().turns()[0].prompt, "/shout the parser");
    r.out.clear();
    run(&mut r, "/nothing-here").await;
    assert!(r.out.text().contains("unknown command /nothing-here"), "{}", r.out.text());
}

#[tokio::test]
async fn a_recipe_runs_its_steps_in_order_and_lists_with_recipe() {
    let mut r = rig("recipe", ECHO_PROMPT);
    write_ext(&r, ".jev/recipes/two.md", "---\ndescription: Two steps\n---\n## First\nstep-one for $1\n## Second\nstep-two");
    run(&mut r, "/recipe").await;
    assert!(r.out.text().contains("/two") && r.out.text().contains("2 steps"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/recipe two alpha").await;
    let o = r.out.text();
    assert!(o.contains("step 1/2: First") && o.contains("step-one for alpha") && o.contains("step-two"), "{o}");
    let turns = r.repl.log().turns();
    assert_eq!((turns.len(), turns[0].prompt.as_str(), turns[1].prompt.as_str()), (2, "/two alpha [1/2]", "/two alpha [2/2]"));
    r.out.clear();
    run(&mut r, "/recipe missing").await;
    assert!(r.out.text().contains("no recipe named missing"), "{}", r.out.text());
}

#[tokio::test]
async fn a_recipe_stops_at_the_first_step_that_fails() {
    let mut r = rig("recipe-stop", "printf 'FAIL:boom\\n'; exit 1");
    write_ext(&r, ".jev/recipes/two.md", "## A\none\n## B\ntwo");
    run(&mut r, "/recipe two").await;
    assert_eq!(r.repl.log().turns().len(), 1, "the second step was not sent");
}

#[tokio::test]
async fn a_command_file_with_a_name_that_cannot_be_used_says_why() {
    let mut r = rig("bad-name", ECHO_PROMPT);
    write_ext(&r, ".kael/commands/Fix-Bug.md", "Fix the bug");
    for typed in ["/Fix-Bug", "/fix-bug"] {
        r.out.clear();
        run(&mut r, typed).await;
        assert!(r.out.text().contains("not a usable name"), "{typed}: {}", r.out.text());
    }
}

#[tokio::test]
async fn a_broken_command_and_one_that_lost_its_name_say_why() {
    let mut r = rig("broken-cmd", ECHO_PROMPT);
    write_ext(&r, ".kael/commands/empty.md", "---\ndescription: x\n---\n");
    write_ext(&r, ".kael/commands/plugin.md", "mine");
    write_ext(&r, ".kael/recipes/bad.md", "---\ndescription: x\n---\n");
    run(&mut r, "/empty").await;
    assert!(r.out.text().contains("no body"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/plugins").await;
    assert!(r.out.text().contains("/plugin is a built-in"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/recipe").await;
    let recipes = r.out.text().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(recipes.contains("bad.md: nothing to run"), "{recipes}");
}

#[tokio::test]
async fn a_settings_file_that_cannot_be_read_is_named_under_the_plugins() {
    let mut r = rig("plugins-unread", ECHO_PROMPT);
    write_ext(&r, ".claude/settings.json", "{");
    run(&mut r, "/plugins").await;
    let text = r.out.text().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text.contains(".claude/settings.json is not valid JSON, so Kael can't tell all of what is installed and on"), "{text}");
}

/// In a home folder of its own: the person's own plugins bring good ones.
#[test]
fn skill_as_text_names_a_broken_skill_when_there_is_no_good_one() {
    let home = kael_testkit::scratch_dir::scratch_dir("repl", "skill-broken-home");
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "repl::session::tests::extension_tests::names_a_broken_skill_in_a_home", "--ignored", "--nocapture"])
        .envs([("HOME", ""), ("CLAUDE_CONFIG_DIR", ".claude"), ("CODEX_HOME", ".codex"), ("GROK_HOME", ".grok"), ("KAEL_CONFIG_DIR", "kael"), ("XDG_STATE_HOME", "state")].map(|(name, path)| (name, home.join(path))))
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

#[tokio::test]
#[ignore = "run by skill_as_text_names_a_broken_skill_when_there_is_no_good_one"]
async fn names_a_broken_skill_in_a_home() {
    let mut r = rig("skill-broken", ECHO_PROMPT);
    write_ext(&r, ".kael/skills/empty/SKILL.md", "---\ndescription: x\n---\n");
    run(&mut r, "/skill").await;
    let text = r.out.text().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text.contains("no skills yet") && text.contains("nothing to run, the file has no body"), "{text}");
}

#[tokio::test]
async fn a_skill_whose_name_opens_a_screen_now_says_so() {
    let mut r = rig("skill-taken", ECHO_PROMPT);
    write_ext(&r, ".kael/skills/plugin/SKILL.md", "Mine");
    write_ext(&r, ".kael/skills/usage/SKILL.md", "Look it up");
    run(&mut r, "/skill plugin").await;
    assert!(r.out.text().contains("/plugin is a built-in"), "{}", r.out.text());
    run(&mut r, "/skill usage").await;
    assert_eq!(r.repl.log().turns().len(), 1, "it runs by /skill, though /usage is something else");
}
