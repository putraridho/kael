use super::*;

    #[test]
    fn answer_fenced_code() {
        let t = "before\n```text\nfn main() {\n\n    let x = 1;\n}\n```\nafter";
        assert_eq!(
            answer_text(t, ON, 80),
            format!("{}\n  {}\n    {}\n\n    {}\n    {}\n{}", ink("before"), lk().faint("text"), lk().secondary("fn main() {"), lk().secondary("    let x = 1;"), lk().secondary("}"), ink("after"))
        );
        assert_eq!(answer_text("~~~\ncode\n~~~~", ON, 80), format!("    {}", lk().secondary("code")));
        let long = format!("```\n# not a heading **x** {}\n```", "word ".repeat(40));
        let out = answer_text(&long, ON, 30);
        assert!(strip_ansi(&out).contains("# not a heading **x**"));
        assert!(out.split('\n').count() > 1 && out.split('\n').all(|l| display_width(l) <= 30), "a long code line wraps: {out:?}");
        assert_eq!(answer_text("````\n```\nstill code\n````\nprose", ON, 80), format!("    {}\n    {}\n{}", lk().secondary("```"), lk().secondary("still code"), ink("prose")));
        assert_eq!(answer_text("```\n```rust\n```", ON, 80), format!("    {}", lk().secondary("```rust")));
        assert_eq!(answer_text("use ```x``` here", ON, 80), ink(&format!("use {} here", code("x"))));
    }

    #[test]
    fn known_languages_are_highlighted_and_keep_their_layout() {
        let t = "```rust\n    let s = \"hi\";\n\nfn f() {}\n```";
        let out = answer_text(t, ON, 80);
        let lines: Vec<&str> = out.split('\n').collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(strip_ansi(&out), "  rust\n        let s = \"hi\";\n\n    fn f() {}");
        assert!(lines[1].contains(&lk().strong("let")) && lines[1].contains(&lk().secondary("\"hi\"")), "{out:?}");
        assert!(lines[3].contains(&lk().strong("fn")), "{out:?}");
        let long = format!("```rust\nlet x = \"{}\";\n```", "word ".repeat(40));
        assert!(answer_text(&long, ON, 30).split('\n').all(|l| display_width(l) <= 30));
    }

    #[test]
    fn diff_blocks_colour_added_and_removed_lines() {
        let out = answer_text("```diff\n@@ -1 +1 @@\n-old\n+new\n ctx\n```", ON, 80);
        assert!(out.contains(&lk().secondary("@@ -1 +1 @@")), "{out:?}");
        assert!(out.contains(&format!("    {}", lk().alert("-old"))), "{out:?}");
        assert!(out.contains(&format!("    {}", lk().added("+new"))), "{out:?}");
    }

    #[test]
    fn highlighted_blocks_have_no_escapes_with_style_off() {
        let t = "```rust\nfn main() { let s = \"x\"; }\n```\n```diff\n+a\n-b\n```\n| a | b |\n|---|---|\n| 1 | 2 |\n[t](http://u)";
        assert_eq!(answer_text(t, OFF, 80), t);
        let tty_plain = Style::resolve(true, Some("1"), None, None);
        no_esc(&answer_text(t, tty_plain, 80));
    }

    #[test]
    fn answer_unclosed_fence_swallows_the_rest_as_code() {
        let out = answer_text("```txt\nprint(1)\n# still code\n**not bold**", ON, 80);
        assert_eq!(
            out,
            format!("  {}\n    {}\n    {}\n    {}", lk().faint("txt"), lk().secondary("print(1)"), lk().secondary("# still code"), lk().secondary("**not bold**"))
        );
        assert_eq!(answer_text("```", ON, 80), "");
    }
