use super::*;
use crate::render::look::Look;
use crate::render::ColorDepth;

    #[test]
    fn a_run_of_calls_reads_as_one_sentence() {
        let mut g = ToolGroup::default();
        assert!(g.is_empty() && tool_group_row(&g, OFF, 80).is_empty());
        for t in ["Read", "Read", "Grep", "LS", "Bash", "Bash", "WebFetch", "mcp__github__create_issue", "Edit"] {
            g.call(t);
        }
        g.edit("/p/src/parser.rs", 4, 12);
        let wide = tool_group_row(&g, OFF, 200);
        assert!(
            wide.starts_with("       → edit   parser.rs · read 2 files · listed 1 folder · searched 1 · fetched 1 page · ran 2 commands · called 1 tool   +12 −4  ")
                && wide.ends_with("✓ all exit 0")
                && crate::render::display_width(&wide) == 200,
            "flush right where the full-width row ends: {wide:?}"
        );
        let mut new = ToolGroup::default();
        new.call("Write");
        new.edit("README.md", 0, 3);
        new.call("Bash");
        new.failed();
        let row = tool_group_row(&new, OFF, 80);
        assert!(row.starts_with("       → create README.md · ran 1 command   +3") && row.ends_with("· 1 failed"), "file names keep their case: {row:?}");
        let lk = Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK);
        let on = tool_group_row_in(&new, None, &lk, 80);
        assert!(on.contains(&lk.strong("create")) && on.contains(&lk.secondary(" README.md · ran 1 command")) && on.contains(&lk.faint("→")) && on.contains(&lk.added("+3")) && on.contains(&lk.alert("· 1 failed")), "{on:?}");
        assert_eq!(strip_ansi(&tool_group_row(&new, ON, 80)), tool_group_row(&new, OFF, 80));
        let mut reads = ToolGroup::default();
        reads.call("Read");
        assert_eq!(tool_group_row(&reads, OFF, 80), "       → read   1 file", "no commands, nothing to say on the right");
        let live = tool_group_live_row(&reads, Some((ToolKind::File, 1)), OFF, 200);
        assert!(live.ends_with("● reading 1") && crate::render::display_width(&live) == 200, "flush right where the full-width row ends: {live:?}");
        let mut many = ToolGroup::default();
        for f in ["a.rs", "b.rs", "c.rs"] {
            many.call("Edit");
            many.edit(f, 1, 1);
        }
        assert_eq!(tool_group_row(&many, OFF, 80), "       → edit   3 files   +3 −3");
        assert!(crate::render::display_width(&tool_group_row(&g, OFF, 30)) <= 30);
        assert!(tool_failed("Read", false, "") && !tool_failed("Read", true, "FAILED"));
        assert!(!tool_failed("Bash", true, "test result: FAILED. 1 failed"), "only the exit status says a command failed");
    }

    #[test]
    fn empty_group_with_running_call_shows_live_indicator_and_all_provider_kinds_fold() {
        let g = ToolGroup::default();
        let live = tool_group_live_row(&g, Some((ToolKind::Command, 1)), OFF, 80);
        assert!(live.starts_with("       → run") && live.ends_with("● running 1"), "{live:?}");
        assert_eq!(tool_kind("view_file"), ToolKind::File);
        assert_eq!(tool_kind("replace_file_content"), ToolKind::Edit);
        assert_eq!(tool_kind("grep_search"), ToolKind::Search);
        assert_eq!(tool_kind("list_dir"), ToolKind::Directory);
        assert_eq!(tool_kind("run_command"), ToolKind::Command);
    }
