use super::*;
use crate::render::look::Look;
use crate::render::ColorDepth;
use std::time::Duration;

    #[test]
    fn commands_that_only_look_fold_into_the_run() {
        for (cmd, kind) in [
            ("sed -n '888,1132p' /tmp/pr.diff", ToolKind::File),
            ("nl -ba src/a.tsx | sed -n '1,330p'", ToolKind::File),
            ("cat a.rs && head -5 b.rs", ToolKind::File),
            ("rg 'a|b' src", ToolKind::Search),
            ("grep -rn foo . | wc -l", ToolKind::Search),
            ("kael-grep -g '*.rs' foo crates/", ToolKind::Search),
            ("ls -la", ToolKind::Directory),
            ("cd web && git diff HEAD~1", ToolKind::Command),
            ("git status --short --branch && printf '\\n--- PR ---\\n' && gh pr view 2598 --repo a/b", ToolKind::Command),
            ("gh pr diff 12", ToolKind::Command),
            ("git log --oneline -5 2>/dev/null", ToolKind::Command),
        ] {
            assert_eq!(looking_command(cmd), Some(kind), "{cmd}");
        }
        for cmd in ["cargo test -p watch", "sed -i 's/a/b/' x.rs", "cat a > b", "git commit -m x", "git branch -D old", "find . -delete", "rg foo; rm -rf x", "pnpm tsc --noEmit"] {
            assert_eq!(looking_command(cmd), None, "{cmd} changes or tests something");
        }
        assert_eq!(folded_kind("Bash cargo test"), None);
        assert_eq!(folded_kind("shell cat a.rs"), Some(ToolKind::File));
        assert_eq!(folded_kind("Read a.rs"), Some(ToolKind::File));
        assert_eq!(command_of("Bash cargo test"), Some("cargo test"));
        assert_eq!(command_of("Bash"), None);
        assert_eq!(command_of("run_shell_command   "), None);
        assert_eq!(command_of("Read a.rs"), None);
    }

    #[test]
    fn a_command_row_says_how_it_exited_on_the_raised_band() {
        let lk = Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK);
        let off = Look::with(OFF, ColorDepth::TrueColor, crate::render::look::DARK);
        let ok = shell_row("cargo test -p kael-tui render::", true, Some(0), Duration::from_millis(48_000), 120, &off);
        assert!(ok.starts_with("       $ cargo test -p kael-tui render::") && ok.ends_with("✓ exit 0 · 48s"), "{ok:?}");
        assert_eq!(ok.chars().count(), 120, "the status sits where the full-width row ends");
        let failed = shell_row("cargo test", false, Some(101), Duration::from_millis(2_300), 120, &lk);
        assert!(failed.contains(&lk.strong_alert("✗ exit 101 · 2.3s")) && failed.contains(&lk.faint("$")) && failed.contains(&lk.ink("cargo test")), "{failed:?}");
        assert!(failed.starts_with("\x1b[48;2;38;37;41m") && strip_ansi(&failed).chars().count() == 120, "the band runs the width: {failed:?}");
        let good = shell_row("make", true, None, Duration::from_millis(100), 80, &lk);
        assert!(good.contains(&lk.added("✓ exit 0 · 0.1s")), "{good:?}");
        assert_eq!(strip_ansi(&shell_row("x", false, None, Duration::ZERO, 40, &off)).trim_end(), format!("       $ x{}✗ failed · 0.0s", " ".repeat(15)));
        assert_eq!(shell_row_unfinished("sleep 300", 40, &off), "       $ sleep 300", "no status it cannot claim");
        let long = shell_row(&"y".repeat(300), true, Some(0), Duration::ZERO, 50, &lk);
        assert!(crate::render::display_width(&long) <= 50 && strip_ansi(&long).contains("✓ exit 0"), "the command gives way first: {long:?}");
    }

    #[test]
    fn paths_and_links_are_recognised() {
        use crate::render::text::{looks_like_path, looks_like_url};
        for p in ["src/lib.rs", "owner-team-model-section.tsx", "~/Playground/app", "target/", "./run.sh", "a/b/c", "src/a.rs:12", ".env"] {
            assert!(looks_like_path(p), "{p}");
        }
        for p in ["NiceModal.show", "and/or", "x", "foo(bar)", "--flag", "https://a.io", "a b.rs", "v1.2", "/diff", "/undo", "/model"] {
            assert!(!looks_like_path(p), "{p}");
        }
        assert!(looks_like_url("https://github.com/a/b/pull/2598") && !looks_like_url("github.com"));
    }
