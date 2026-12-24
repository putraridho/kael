use super::*;
use crate::render::look::Look;
use crate::render::ColorDepth;

    #[test]
    fn an_edit_with_a_known_start_numbers_its_lines_and_tints_them_with_colour() {
        let removed = vec!["let a = 1;".to_string()];
        let added = vec!["let a = 2;".to_string(), "let b = 3;".to_string()];
        let head = format!("       +2 −1 {}", "┄".repeat(80 - 13));
        assert_eq!(edit_preview_at(&removed, &added, Some(9), OFF, 80), format!("{head}\n        9 - let a = 1;\n        9 + let a = 2;\n       10 + let b = 3;"));
        let lk = Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK);
        let on = edit_preview_in(&removed, &added, Some(9), &lk, 40);
        let rows: Vec<&str> = on.lines().collect();
        assert!(rows[1].contains("\x1b[48;2;51;32;27m") && rows[1].contains("38;2;239;125;97"), "a removed line: rust on the removed tint: {:?}", rows[1]);
        assert!(rows[2].contains("\x1b[48;2;31;42;28m") && rows[2].contains("38;2;156;203;138"), "an added line: green on the added tint: {:?}", rows[2]);
        assert!(rows[1].contains("\x1b[38;2;138;132;120m 9"), "line numbers are faint: {:?}", rows[1]);
        for row in &rows {
            assert_eq!(crate::render::display_width(&strip_ansi(row)), 40, "the band runs the width: {row:?}");
        }
        assert_eq!(edit_preview_at(&removed, &added, None, OFF, 80), edit_preview(&removed, &added, OFF, 80));
    }


    #[test]
    fn an_edit_shows_a_small_diff_and_counts_the_rest() {
        let removed = vec!["let a = 1;".to_string()];
        let added = vec!["let a = 2;".to_string(), "let b = 3;".to_string()];
        let head = format!("       +2 −1 {}", "┄".repeat(80 - 13));
        assert_eq!(edit_preview(&removed, &added, OFF, 80), format!("{head}\n       - let a = 1;\n       + let a = 2;\n       + let b = 3;"));
        let many: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();
        let new_file = edit_preview(&[], &many, OFF, 80);
        assert!(new_file.starts_with("       new file, 10 lines ┄┄┄"), "{new_file}");
        assert!(new_file.contains("\n       + line 0\n"), "{new_file}");
        assert!(new_file.ends_with("\n       … 4 more lines · /diff after the turn"), "{new_file}");
    }
