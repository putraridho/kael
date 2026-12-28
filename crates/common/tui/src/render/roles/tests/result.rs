use super::*;
use crate::render::look::Look;
use crate::render::ColorDepth;

    fn truecolor() -> Look {
        Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK)
    }

    const ALERT: &str = "38;2;239;125;97";

    #[test]
    fn a_failed_call_under_the_run_says_what_and_how_it_failed() {
        let out = "running 4 tests\ntest empty ... FAILED\n\ntest result: FAILED. 3 passed; 1 failed";
        let rows = tool_failure_rows("Bash cargo test parser", false, out, Path::new("/p"), OFF, 80);
        assert_eq!(
            rows,
            vec![
                "       ✗ bash   cargo test parser",
                "                running 4 tests",
                "                test empty ... FAILED",
                "                test result: FAILED. 3 passed; 1 failed",
            ]
        );
        let rows = tool_failure_rows_in("Read /p/a.rs", false, "no such file", Path::new("/p"), &truecolor(), 80);
        assert!(rows[0].contains(&format!("\x1b[{ALERT}m✗")) && strip_ansi(&rows[0]) == "       ✗ read   a.rs" && rows.len() == 2, "{rows:?}");
        assert!(rows[1].contains(&format!("\x1b[{ALERT}mno such file")) && strip_ansi(&rows[1]) == "                no such file", "the error under it, in rust: {rows:?}");
        let mcp_rows = tool_failure_rows("call_mcp_tool linear list_issues", false, "unauthorized", Path::new("/p"), OFF, 80);
        assert_eq!(mcp_rows, vec!["       ✗ linear·list_issues", "                unauthorized"]);
    }


    #[test]
    fn results_say_what_the_person_wants_to_know() {
        let r = |tool: &str, ok: bool, text: &str| tool_result_row(tool, ok, text, OFF, 80);
        let under = |s: &str| format!("{}{s}", " ".repeat(16));
        assert_eq!(r("Read", true, "1→a\n2→b\n3→c"), Some(under("3 lines")));
        assert_eq!(r("Grep", true, ""), Some(under("no matches")));
        assert_eq!(r("Glob", true, "a\nb"), Some(under("2 paths")));
        assert_eq!(r("Bash", true, "running 3 tests\n\ntest result: ok. 3 passed"), Some(under("test result: ok. 3 passed  (+1 lines)")));
        assert_eq!(r("shell", true, ""), Some(under("done, no output")));
        assert_eq!(r("Bash", false, "error: no such file\nmore"), Some(under("✗ error: no such file")));
        assert_eq!(r("Edit", true, "The file was updated"), None, "the diff above says it");
        assert_eq!(r("edit_file", true, "updated"), None);
        assert_eq!(r("replace_file_content", true, "updated"), None);
        assert_eq!(r("read_file", true, "a\nb"), Some(under("2 lines")));
        assert_eq!(r("search_file_content", true, ""), Some(under("no matches")));
        assert_eq!(r("list_directory", true, "a.rs"), Some(under("1 path")));
        assert_eq!(r("run_shell_command", true, "first\nlast"), Some(under("last  (+1 lines)")));
        let quiet = tool_result_row_in("Read", true, "a", &truecolor(), 80).unwrap_or_default();
        assert!(quiet.contains("38;2;138;132;120"), "a result that went well is faint: {quiet:?}");
        let logged = tool_result_row_in("Bash", true, "test empty ... FAILED\ntest result: FAILED. 3 passed; 1 failed", &truecolor(), 80).unwrap_or_default();
        assert!(!logged.contains(ALERT) && !strip_ansi(&logged).contains('✗'), "only the exit status says a command failed: {logged:?}");
        assert!(tool_result_row_in("Bash", false, "boom", &truecolor(), 80).is_some_and(|s| s.contains(&format!("\x1b[{ALERT}mboom"))));
        let styled = tool_result_row("Bash", false, "boom", ON, 80).unwrap_or_default();
        assert_eq!(strip_ansi(&styled), under("✗ boom"));
    }


    #[test]
    fn failing_output_is_folded_under_the_result_row_and_quiet_output_is_not() {
        let long = (0..9).map(|i| format!("error line {i}")).collect::<Vec<_>>().join("\n");
        let out = tool_output_fold("Bash", false, &long, OFF, 80).unwrap_or_default();
        let rows: Vec<&str> = out.lines().collect();
        assert_eq!(rows.len(), FOLD_KEEP + 1, "{out}");
        assert_eq!(rows[0], "                error line 1", "line 0 is on the result row above");
        assert_eq!(rows[FOLD_KEEP], "                … +4 lines (output cut)");
        assert!(tool_output_fold("Bash", true, "a\nb\nc", OFF, 80).is_none());
        assert!(tool_output_fold("Bash", false, "one line", OFF, 80).is_none());
        for row in tool_output_fold("Bash", false, &long, ON, 30).unwrap_or_default().lines() {
            assert!(crate::render::display_width(&strip_ansi(row)) <= 30, "{row:?}");
        }
    }
