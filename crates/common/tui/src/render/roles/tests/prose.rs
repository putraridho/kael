use super::*;
use crate::render::look::Look;

    #[test]
    fn thinking_shows_every_line_behind_a_rule_under_an_empty_gutter() {
        assert_eq!(thinking_block("one\ntwo", OFF, 80), "       thought\n       │ one\n       │ two");
        let long = thinking_block("a\nb\nc\nd\ne", OFF, 80);
        assert_eq!(long.lines().count(), 6, "nothing is cut: {long}");
        assert_eq!(thinking_block("one\n\n\ntwo", OFF, 80), "       thought\n       │ one\n       │\n       │ two", "paragraphs stay apart");
        let wide = thinking_block(&"word ".repeat(60), OFF, 200);
        assert!(wide.lines().all(|r| crate::render::display_width(r) <= 200), "uses the full terminal width: {wide}");
    }

    #[test]
    fn a_long_line_of_thinking_is_cut_at_its_fifth_row() {
        let block = thinking_block(&"word ".repeat(200), OFF, 40);
        let body: Vec<&str> = block.lines().skip(1).collect();
        assert_eq!(body.len(), THOUGHT_LINE_ROWS, "{block}");
        assert!(body.last().is_some_and(|r| r.ends_with('…')), "{block}");
        assert!(block.lines().all(|r| crate::render::display_width(r) <= 40), "{block}");
        let two = thinking_block(&format!("{}\nnext", "word ".repeat(200)), OFF, 40);
        assert!(two.ends_with("│ next"), "only that line is cut; the next still shows: {two}");
        let five = thinking_block(&"word ".repeat(30), OFF, 40);
        assert!(five.lines().count() <= THOUGHT_LINE_ROWS + 1 && !five.contains('…'), "a line that fits in five rows is whole: {five}");
    }

    #[test]
    fn a_reasoning_summary_title_heads_the_thought() {
        let titled = thinking_block("**Inspecting the renderer**\n\nI should read **prose.rs** first.", OFF, 80);
        assert_eq!(titled, "       thought · Inspecting the renderer\n       │ I should read prose.rs first.");
        assert_eq!(thinking_block("**a** and **b**", OFF, 80), "       thought\n       │ a and b", "inline bold is not a title");
    }

    #[test]
    fn narration_is_secondary_and_the_answer_sits_under_its_speaker() {
        assert_eq!(narration("Let me look.\n", OFF, 80), "       Let me look.");
        assert!(narration("x", ON, 80).contains(&Look::new(ON).secondary("x")), "secondary: legible without competing with the answer");
        assert_eq!(answer_panel("One.\n\nTwo.\n", "codex", OFF, 80), "\ncodex  One.\n\n       Two.");
        assert_eq!(answer_panel("One.", "", OFF, 80), "\n       One.");
        assert!(answer_panel("One.", "opus", ON, 80).contains(&Look::new(ON).strong("opus")), "the speaker in bold ink");
        assert_eq!(answer_block("The answer.\n", 0), "\nThe answer.");
        assert_eq!(answer_block("One.\n\nTwo.\n", 2), "\n  One.\n\n  Two.");
        no_esc(&strip_ansi(&narration("a", ON, 80)));
    }

    #[test]
    fn the_speaker_is_the_model_family_or_the_provider() {
        assert_eq!(speaker_name("claude", "claude-opus-5-5"), "opus");
        assert_eq!(speaker_name("claude", "sonnet-5-5"), "sonnet");
        assert_eq!(speaker_name("claude", ""), "claude");
        assert_eq!(speaker_name("codex", "gpt-6.1-sol"), "codex");
        assert_eq!(speaker_name("antigravity", "gemini-3"), "agy");
        assert_eq!(speaker_name("opencode-go", "glm-5.4"), "go");
        assert_eq!(speaker_name("deepseek", "v4"), "deepse", "cut to the column");
        assert_eq!(speaker_from_label("codex · gpt-6.1-sol"), "codex");
        assert_eq!(speaker_from_label("claude · claude-opus-5-5"), "opus");
        assert_eq!(speaker_from_label("thinking"), "");
    }
