use super::*;
use crate::render::look::Look;
use crate::render::ColorDepth;

    fn truecolor() -> Look {
        Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn tool_rows_are_steps_with_a_bold_verb_under_an_empty_gutter_with_paths_relative() {
        let row = tool_row("Read /p/src/a.rs", Path::new("/p"), OFF, 80);
        assert_eq!(row, "       → read   src/a.rs");
        assert_eq!(tool_row("Bash cargo test watch", Path::new("/p"), OFF, 80), "       → bash   cargo test watch");
        assert_eq!(tool_row("TodoWrite", Path::new("/p"), OFF, 80), "       → todowrite", "a long verb gets one space and no detail adds none");
        let styled = tool_row_in("Read /p/src/a.rs", Path::new("/p"), &truecolor(), 80);
        let lk = truecolor();
        assert!(styled.contains(&lk.faint("→")) && styled.contains(&lk.strong("read")) && styled.contains(&lk.link("src/a.rs")), "faint arrow, bold verb, the path as a link: {styled:?}");
        assert_eq!(strip_ansi(&styled), row);
        assert!(crate::render::display_width(&tool_row(&"x".repeat(300), Path::new("/p"), OFF, 40)) <= 40);
    }

    #[test]
    fn tool_rows_shorten_project_paths_and_keep_one_clean_line() {
        let dir = Path::new("/home/me/proj");
        for (summary, want) in [
            ("Edit /home/me/proj/src/a.rs", "edit   src/a.rs"),
            ("Read /home/me/proj2/x.rs", "read   /home/me/proj2/x.rs"),
            ("Read /home/me/proj-old/x.rs", "read   /home/me/proj-old/x.rs"),
            ("Bash cd /home/me/proj && cargo test", "bash   cd . && cargo test"),
            ("Bash ls /home/me/proj/", "bash   ls ."),
            ("Grep foo --path=/home/me/proj/src", "grep   foo --path=src"),
            ("Bash echo a\n  b\tc", "bash   echo a b c"),
            ("Write /home/me/proj/a.rs and /home/me/proj/b.rs", "write  a.rs and b.rs"),
        ] {
            assert_eq!(tool_row(summary, dir, OFF, 80), format!("       → {want}"), "{summary}");
        }
        assert_eq!(tool_row("Edit /p/a.rs", Path::new("/p/"), OFF, 80), "       → edit   a.rs");
        assert_eq!(tool_row("Edit /p/a.rs", Path::new("/"), OFF, 80), "       → edit   /p/a.rs");
        let hostile = tool_row("Bash \x1b[2Jrm", Path::new("/p"), OFF, 40);
        assert!(!hostile.contains('\x1b'), "{hostile:?}");
        assert_eq!(hostile, "       → bash   rm");
        let cmd = format!("Bash {}", "cargo test --all-targets ".repeat(10));
        for w in [crate::render::MIN_WIDTH, 30, 50, 120] {
            let s = tool_row(&cmd, Path::new("/p"), ON, w);
            assert!(crate::render::display_width(&s) <= w, "{w}");
            assert!(strip_ansi(&s).ends_with('…') || w >= 120);
        }
    }


    #[test]
    fn delegation_has_its_own_mark_and_a_worker_result_says_who_did_what() {
        let row = tool_row("mcp__kael__delegate write the parser tests", Path::new("/p"), OFF, 80);
        assert_eq!(row, "       ⇉ write the parser tests");
        assert_eq!(tool_row("jev__delegate write the parser tests", Path::new("/p"), OFF, 80), "       ⇉ write the parser tests");
        assert_eq!(tool_row("Agent write the parser tests", Path::new("/p"), OFF, 80), "       ⇉ write the parser tests");
        assert_eq!(tool_row("spawn_agent write the parser tests", Path::new("/p"), OFF, 80), "       ⇉ write the parser tests");
        assert_eq!(tool_row("mcp__kael__delegate", Path::new("/p"), OFF, 80), "       ⇉ delegate");
        assert!(tool_row_in("Agent x", Path::new("/p"), &truecolor(), 80).contains("38;2;242;239;232"), "a hand-off is in ink");
        assert_eq!(tool_row("mcp__github__create_issue x", Path::new("/p"), OFF, 80), "       → github·create_issue x");
        let done = "worker w1 (gemini gemini-4-argon): done\nfiles changed (2):\n  a.rs +3 −1\nworker report:\nok";
        assert_eq!(tool_result_row("mcp__kael__delegate", true, done, OFF, 80).as_deref(), Some("                w1 gemini · done · 2 files"));
        let retried = "worker w7-3 (claude sonnet): done\ntook over from: w7-2 agy\nretry: agy hit its limit\nfiles changed: none\nworker report:\nok";
        assert_eq!(tool_result_row("mcp__kael__delegate", true, retried, OFF, 80).as_deref(), Some("                w3 claude · took over from w2 agy · done · no files"), "a part taken over says from whom");
        let failed = "worker w2 (codex gpt-6): FAILED\nerror: limit";
        let row = tool_result_row_in("mcp__kael__delegate", true, failed, &truecolor(), 80).unwrap_or_default();
        assert!(row.contains("\x1b[38;2;239;125;97mFAILED"), "{row:?}");
        assert!(!row.contains("✗"), "a worker that ran and reported is not a failed call: {row:?}");
        assert_eq!(display_tool("mcp__kael__show_diff"), "Show diff");
    }

    #[test]
    fn provider_tool_names_and_mcp_calls_render_with_clean_verbs() {
        let p = Path::new("/p");
        assert_eq!(tool_row("read_file /p/src/lib.rs", p, OFF, 80), "       → read   src/lib.rs");
        assert_eq!(tool_row("view_file /p/src/lib.rs", p, OFF, 80), "       → read   src/lib.rs");
        assert_eq!(tool_row("edit_file /p/src/lib.rs", p, OFF, 80), "       → edit   src/lib.rs");
        assert_eq!(tool_row("replace_file_content /p/src/lib.rs", p, OFF, 80), "       → edit   src/lib.rs");
        assert_eq!(tool_row("write_file /p/src/new.rs", p, OFF, 80), "       → write  src/new.rs");
        assert_eq!(tool_row("write_to_file /p/src/new.rs", p, OFF, 80), "       → write  src/new.rs");
        assert_eq!(tool_row("run_shell_command cargo test", p, OFF, 80), "       → run    cargo test");
        assert_eq!(tool_row("search_file_content needle", p, OFF, 80), "       → grep   needle");
        assert_eq!(tool_row("list_directory /p/src", p, OFF, 80), "       → ls     src");
        assert_eq!(tool_row("call_mcp_tool linear list_issues", p, OFF, 80), "       → linear·list_issues");
        assert_eq!(tool_row("call_mcp_tool kael delegate write tests", p, OFF, 80), "       ⇉ write tests");
    }
