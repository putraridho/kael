//! Argument-parsing tests for `kael-grep`.

use super::*;

fn parse(items: &[&str]) -> Result<CliAction, String> {
    let owned: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    parse_args(&owned)
}

fn run(items: &[&str]) -> GrepOptions {
    match parse(items).unwrap() {
        CliAction::Run(opts) => opts,
        other => panic!("expected Run, got {other:?}"),
    }
}

fn with_pattern(pattern: &str) -> GrepOptions {
    GrepOptions { patterns: vec![pattern.to_string()], ..GrepOptions::default() }
}

#[test]
fn help_short_and_long() {
    assert_eq!(parse(&["-h"]).unwrap(), CliAction::Help);
    assert_eq!(parse(&["--help"]).unwrap(), CliAction::Help);
}

#[test]
fn version_short_and_long() {
    assert_eq!(parse(&["-V"]).unwrap(), CliAction::Version);
    assert_eq!(parse(&["--version"]).unwrap(), CliAction::Version);
}

#[test]
fn help_and_version_win_even_after_a_pattern() {
    assert_eq!(parse(&["needle", "-h"]).unwrap(), CliAction::Help);
    assert_eq!(parse(&["-V", "needle"]).unwrap(), CliAction::Version);
}

#[test]
fn only_a_pattern_gives_default_options_searching_cwd() {
    assert_eq!(run(&["needle"]), with_pattern("needle"));
    assert_eq!(run(&["needle"]).paths, vec![PathBuf::from(".")]);
}

#[test]
fn default_limits_match_the_documented_constants() {
    let d = GrepOptions::default();
    assert_eq!((d.max_per_file, d.max_total, d.max_line_chars), (20, 100, 240));
    assert_eq!(DEFAULT_MAX_PER_FILE, 20);
    assert_eq!(DEFAULT_MAX_TOTAL, 100);
    assert_eq!(DEFAULT_MAX_LINE_CHARS, 240);
    assert_eq!((d.before, d.after), (0, 0));
    assert!(!d.ignore_case && !d.fixed_strings && !d.no_ignore && !d.quiet);
}

#[test]
fn every_positional_after_the_pattern_is_a_path() {
    let o = run(&["needle", "src", "tests", "docs/a.md"]);
    assert_eq!(o.patterns, ["needle"]);
    assert_eq!(o.paths, vec![PathBuf::from("src"), PathBuf::from("tests"), PathBuf::from("docs/a.md")]);
}

#[test]
fn after_context_takes_a_separate_value() {
    let o = run(&["-A", "3", "p"]);
    assert_eq!((o.before, o.after), (0, 3));
}

#[test]
fn before_context_takes_a_separate_value() {
    let o = run(&["-B", "2", "p"]);
    assert_eq!((o.before, o.after), (2, 0));
}

#[test]
fn dash_c_sets_both_context_sides() {
    let o = run(&["-C", "4", "p"]);
    assert_eq!((o.before, o.after), (4, 4));
}

#[test]
fn context_and_max_count_accept_attached_values() {
    assert_eq!(run(&["-A3", "p"]).after, 3);
    assert_eq!(run(&["-B2", "p"]).before, 2);
    let c = run(&["-C4", "p"]);
    assert_eq!((c.before, c.after), (4, 4));
    assert_eq!(run(&["-m5", "p"]).max_per_file, 5);
}

#[test]
fn max_count_long_forms() {
    assert_eq!(run(&["--max-count", "7", "p"]).max_per_file, 7);
    assert_eq!(run(&["--max-count=8", "p"]).max_per_file, 8);
    assert_eq!(run(&["-m", "9", "p"]).max_per_file, 9);
    assert_eq!(run(&["-m", "0", "p"]).max_per_file, 0);
}

#[test]
fn max_total_and_max_line_accept_both_value_styles() {
    assert_eq!(run(&["--max-total", "11", "p"]).max_total, 11);
    assert_eq!(run(&["--max-total=12", "p"]).max_total, 12);
    assert_eq!(run(&["--max-line", "13", "p"]).max_line_chars, 13);
    assert_eq!(run(&["--max-line=14", "p"]).max_line_chars, 14);
    assert_eq!(run(&["--max-total=0", "p"]).max_total, 0);
}

#[test]
fn globs_keep_their_order_and_both_spellings() {
    let o = run(&["-g", "*.rs", "--glob", "!tests/**", "--glob=*.toml", "p"]);
    assert_eq!(o.globs, vec!["*.rs", "!tests/**", "*.toml"]);
}

#[test]
fn long_boolean_flags() {
    let o = run(&["--ignore-case", "--fixed-strings", "--files-with-matches", "--count", "--quiet", "p"]);
    assert!(o.ignore_case && o.fixed_strings && o.files_with_matches && o.count_only && o.quiet);
}

#[test]
fn short_boolean_flags() {
    let o = run(&["-i", "-F", "-l", "-c", "-q", "p"]);
    assert!(o.ignore_case && o.fixed_strings && o.files_with_matches && o.count_only && o.quiet);
}

#[test]
fn no_ignore_flag() {
    assert!(run(&["--no-ignore", "p"]).no_ignore);
    assert!(!run(&["p"]).no_ignore);
}

#[test]
fn compatibility_flags_are_accepted_and_change_nothing() {
    let o = run(&["-n", "-r", "-R", "--recursive", "--line-number", "p"]);
    assert_eq!(o, with_pattern("p"));
}

#[test]
fn dash_e_supplies_the_pattern_so_the_positional_becomes_a_path() {
    let o = run(&["-e", "foo", "src"]);
    assert_eq!(o.patterns, ["foo"]);
    assert_eq!(o.paths, vec![PathBuf::from("src")]);
}

#[test]
fn dash_e_allows_a_pattern_that_looks_like_a_flag() {
    assert_eq!(run(&["-e", "-x"]).patterns, ["-x"]);
    assert_eq!(run(&["-e", "--flag"]).patterns, ["--flag"]);
}

#[test]
fn double_dash_ends_option_parsing() {
    let o = run(&["--", "-x", "dir"]);
    assert_eq!(o.patterns, ["-x"]);
    assert_eq!(o.paths, vec![PathBuf::from("dir")]);
}

#[test]
fn double_dash_after_the_pattern_makes_dashed_paths_literal() {
    let o = run(&["pat", "--", "-weird", "--also"]);
    assert_eq!(o.patterns, ["pat"]);
    assert_eq!(o.paths, vec![PathBuf::from("-weird"), PathBuf::from("--also")]);
}

#[test]
fn a_lone_dash_is_an_ordinary_pattern() {
    assert_eq!(run(&["-"]).patterns, ["-"]);
}

#[test]
fn every_value_flag_reports_a_missing_value() {
    for flag in ["-A", "-B", "-C", "-m", "-e", "-g", "--glob", "--max-count", "--max-total", "--max-line"] {
        let err = parse(&[flag]).unwrap_err();
        assert!(err.contains("missing value"), "{flag}: {err}");
    }
}

#[test]
fn a_clustered_value_flag_without_a_value_reports_missing_value() {
    let err = parse(&["-iA"]).unwrap_err();
    assert!(err.contains("missing value for -A"), "{err}");
}

#[test]
fn every_numeric_flag_rejects_non_numbers() {
    let cases: [&[&str]; 9] = [
        &["-A", "x", "p"],
        &["-B", "x", "p"],
        &["-C", "x", "p"],
        &["-m", "x", "p"],
        &["--max-total", "x", "p"],
        &["--max-line", "x", "p"],
        &["--max-total=x", "p"],
        &["--max-line=", "p"],
        &["--max-count=1.5", "p"],
    ];
    for case in cases {
        let err = parse(case).unwrap_err();
        assert!(err.contains("invalid number"), "{case:?}: {err}");
    }
}

#[test]
fn negative_numbers_are_rejected() {
    assert!(parse(&["-A", "-1", "p"]).unwrap_err().contains("invalid number"));
}

#[test]
fn unknown_flags_name_the_offender() {
    assert_eq!(parse(&["--no-such", "p"]).unwrap_err(), "unknown option: --no-such");
    assert_eq!(parse(&["-Z", "p"]).unwrap_err(), "unknown option: -Z");
}

#[test]
fn an_unknown_letter_inside_a_cluster_is_reported() {
    assert_eq!(parse(&["-iZ", "p"]).unwrap_err(), "unknown option: -Z");
}

#[test]
fn clusters_of_boolean_flags() {
    let o = run(&["-Fil", "p"]);
    assert!(o.fixed_strings && o.ignore_case && o.files_with_matches);
    let o = run(&["-rnc", "p"]);
    assert!(o.count_only);
}

#[test]
fn a_cluster_may_end_in_an_attached_number() {
    let o = run(&["-inA2", "p"]);
    assert!(o.ignore_case);
    assert_eq!(o.after, 2);
}

#[test]
fn a_cluster_may_end_in_a_detached_number() {
    let o = run(&["-iA", "3", "p"]);
    assert!(o.ignore_case);
    assert_eq!(o.after, 3);
    assert_eq!(o.patterns, ["p"]);
}

#[test]
fn flags_and_positionals_can_interleave() {
    let o = run(&["pat", "-i", "src", "-g", "*.rs", "tests"]);
    assert!(o.ignore_case);
    assert_eq!(o.patterns, ["pat"]);
    assert_eq!(o.paths, vec![PathBuf::from("src"), PathBuf::from("tests")]);
    assert_eq!(o.globs, vec!["*.rs"]);
}

#[test]
fn only_flags_and_no_pattern_is_an_error() {
    assert!(parse(&["-i"]).unwrap_err().contains("missing PATTERN"));
    assert!(parse(&[]).unwrap_err().contains("missing PATTERN"));
}

#[test]
fn help_text_documents_every_flag() {
    let help = help_text();
    for needle in [
        "USAGE", "--ignore-case", "--fixed-strings", "--files-with-matches", "--count", "--quiet", "--glob", "-A", "-B", "-C",
        "--max-count", "--max-total", "--max-line", "--no-ignore", "--help", "--version", "-e",
    ] {
        assert!(help.contains(needle), "help is missing {needle}");
    }
}

#[test]
fn every_dash_e_counts_and_leaves_the_positionals_as_paths() {
    let o = run(&["-e", "foo", "-e", "bar", "src"]);
    assert_eq!(o.patterns, ["foo", "bar"]);
    assert_eq!(o.paths, vec![PathBuf::from("src")]);
}

#[test]
fn a_path_may_come_before_dash_e() {
    let o = run(&["src", "-e", "foo", "--", "-odd"]);
    assert_eq!(o.patterns, ["foo"]);
    assert_eq!(o.paths, vec![PathBuf::from("src"), PathBuf::from("-odd")]);
}
