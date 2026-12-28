use super::*;

    #[test]
    fn answer_headings_bold_and_code() {
        assert_eq!(answer_text("# Title", ON, 80), ink("\x1b[1mTitle\x1b[0m"));
        assert_eq!(answer_text("### Deep ###", ON, 80), ink("\x1b[1mDeep\x1b[0m"));
        assert_eq!(answer_text("#nospace", ON, 80), ink("#nospace"));
        assert_eq!(answer_text("#", ON, 80), ink("#"));
        assert_eq!(answer_text("####### seven", ON, 80), ink("####### seven"));
        assert_eq!(answer_text("use **this** now", ON, 80), ink("use \x1b[1mthis\x1b[0m now"));
        assert_eq!(answer_text("run `cargo test` now", ON, 80), ink(&format!("run {} {} now", code("cargo"), code("test"))));
        use crate::render::look_tests::sgr::{INK, ON_RAISED, RESET};
        assert_eq!(code("x"), format!("{ON_RAISED}{INK}x{RESET}{ON_RAISED}{ON_RAISED}{RESET}"));
        assert_eq!(answer_text("**bold**, then `x`.", ON, 80), ink(&format!("\x1b[1mbold\x1b[0m, then {}.", code("x"))));
        assert_eq!(answer_text("**bold with `code`**", ON, 80), ink(&format!("\x1b[1mbold\x1b[0m \x1b[1mwith\x1b[0m {}", code("code"))));
        assert_eq!(answer_text("a ** b", ON, 80), ink("a ** b"));
        assert_eq!(answer_text("a ` b", ON, 80), ink("a ` b"));
        assert_eq!(answer_text("**unclosed bold", ON, 80), ink("**unclosed bold"));
        assert_eq!(answer_text("2 ** 3 ** 4", ON, 80), ink("2 ** 3 ** 4"));
        assert_eq!(answer_text("``a`b``", ON, 80), ink(&code("a`b")));
        assert_eq!(answer_text("****", ON, 80), ink("****"));
    }

    #[test]
    fn links_show_the_text_then_a_faint_url() {
        assert_eq!(answer_text("see [docs](https://a.io/x) now", ON, 80), ink(&format!("see {} {} now", lk().link("docs"), lk().faint("(https://a.io/x)"))));
        assert_eq!(answer_text("in [mod.rs](file:///home/u/src/mod.rs)", ON, 80), ink(&format!("in {}", lk().link("mod.rs"))), "local file:// URI stays compact");
        assert_eq!(answer_text("[https://a.io](https://a.io)", ON, 80), ink(&lk().link("https://a.io")));
        assert_eq!(answer_text("at https://a.io/pull/2.", ON, 80), ink(&format!("at {}.", lk().link("https://a.io/pull/2"))), "a bare link, its full stop plain");
        assert_eq!(answer_text("in `src/lib.rs` and `NiceModal.show`", ON, 80), ink(&format!("in {} and {}", lk().link("src/lib.rs"), code("NiceModal.show"))), "a path in backticks is a link, a method stays code");
        assert_eq!(strip_ansi(&answer_text("**[b](http://u)**.", ON, 80)), "b (http://u).");
        for t in ["[a] (b)", "[a](b c)", "[](x)", "[a]()", "[a [b](c)", "[a](b"] {
            let out = strip_ansi(&answer_text(t, ON, 80));
            assert!(out.contains('[') || out == "a [b] (c)" || t == "[a [b](c)", "{t:?} -> {out:?}");
        }
        assert_eq!(answer_text("[a](b c)", ON, 80), ink("[a](b c)"));
    }

    #[test]
    fn long_link_urls_wrap() {
        let url = "https://example.com/some/really/long/path/that/never/fits/on/one/line";
        let out = answer_text(&format!("read [the guide]({url}) for more details"), ON, 30);
        assert!(strip_ansi(&out).replace(['\n', ' '], "").contains(url), "{out:?}");
        let path = "docs/a/very/long/relative/path/to/a/file.md";
        let out = answer_text(&format!("[x]({path})"), ON, 20);
        assert!(strip_ansi(&out).replace(['\n', ' '], "").contains(path), "{out:?}");
    }
