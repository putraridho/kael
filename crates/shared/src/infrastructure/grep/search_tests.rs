//! Helper and end-to-end search tests for `kael-grep`.

use super::*;
use kael_testkit::scratch_dir::scratch_dir;

fn parsed(args: &[&str]) -> GrepOptions {
    let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    match parse_args(&owned).unwrap() {
        CliAction::Run(opts) => opts,
        other => panic!("expected Run, got {other:?}"),
    }
}

/// Run `args` against `dir`, returning (found, output with the dir prefix removed).
fn search(args: &[&str], dir: &Path) -> (bool, String) {
    let mut opts = parsed(args);
    opts.paths = vec![dir.to_path_buf()];
    run_opts(&opts, dir)
}

fn run_opts(opts: &GrepOptions, strip: &Path) -> (bool, String) {
    let mut buf = Vec::new();
    let found = run_to_writer(opts, &mut buf).unwrap();
    let out = String::from_utf8(buf).unwrap().replace(&format!("{}/", strip.display()), "");
    (found, out)
}

fn write(dir: &Path, name: &str, content: &str) {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success(), "git {args:?}");
}

fn names(root: &Path, files: Vec<PathBuf>) -> Vec<String> {
    files.iter().map(|f| f.strip_prefix(root).unwrap().to_string_lossy().into_owned()).collect()
}

fn pattern_opts(pattern: &str) -> GrepOptions {
    GrepOptions { pattern: pattern.to_string(), ..GrepOptions::default() }
}

// ---- glob_matches -------------------------------------------------------------------------

#[test]
fn star_matches_within_one_path_segment() {
    assert!(glob_matches("*.rs", "a.rs"));
    assert!(!glob_matches("*.rs", "a.txt"));
    assert!(!glob_matches("*.rs", "dir/a.rs"));
    assert!(glob_matches("*", ""));
    assert!(!glob_matches("*", "a/b"));
}

#[test]
fn question_mark_matches_exactly_one_non_slash_char() {
    assert!(glob_matches("a?c", "abc"));
    assert!(!glob_matches("a?c", "ac"));
    assert!(!glob_matches("a?c", "a/c"));
    assert!(!glob_matches("?", ""));
}

#[test]
fn doublestar_crosses_directories() {
    assert!(glob_matches("**/*.rs", "a.rs"));
    assert!(glob_matches("**/*.rs", "a/b/c.rs"));
    assert!(!glob_matches("**/*.rs", "a/b/c.txt"));
    assert!(glob_matches("**", "a/b/c"));
    assert!(glob_matches("**.rs", "a/b.rs"));
}

#[test]
fn trailing_doublestar_matches_everything_under_a_directory() {
    assert!(glob_matches("src/**", "src/a/b.rs"));
    assert!(glob_matches("src/**", "src/"));
    assert!(!glob_matches("src/**", "lib/a.rs"));
    assert!(!glob_matches("src/**", "src"));
}

#[test]
fn directory_globs_are_anchored_unless_prefixed_with_doublestar() {
    assert!(!glob_matches("tests/**", "src/tests/x.rs"));
    assert!(glob_matches("**/tests/**", "src/tests/x.rs"));
    assert!(glob_matches("**/tests/**", "tests/x.rs"));
}

#[test]
fn doublestar_in_the_middle_spans_zero_or_more_directories() {
    assert!(glob_matches("a/**/b", "a/b"));
    assert!(glob_matches("a/**/b", "a/x/y/b"));
    assert!(!glob_matches("a/**/b", "a/x/y/c"));
}

#[test]
fn literals_match_exactly_and_case_sensitively() {
    assert!(glob_matches("Cargo.toml", "Cargo.toml"));
    assert!(!glob_matches("Cargo.toml", "Cargo.toml2"));
    assert!(!glob_matches("Cargo.toml", "cargo.toml"));
}

#[test]
fn empty_pattern_matches_only_empty_text() {
    assert!(glob_matches("", ""));
    assert!(!glob_matches("", "a"));
    assert!(!glob_matches("a", ""));
}

#[test]
fn star_in_the_middle_of_a_name() {
    assert!(glob_matches("a*b", "ab"));
    assert!(glob_matches("a*b", "axxb"));
    assert!(!glob_matches("a*b", "a/b"));
    assert!(!glob_matches("a*b", "axxbc"));
}

#[test]
fn globs_work_on_characters_not_bytes() {
    assert!(glob_matches("é*", "éa"));
    assert!(glob_matches("?", "é"));
}

// ---- path_allowed_by_globs ----------------------------------------------------------------

fn allowed(root: &str, path: &str, globs: &[&str]) -> bool {
    let globs: Vec<String> = globs.iter().map(|g| g.to_string()).collect();
    path_allowed_by_globs(Path::new(root), Path::new(path), &globs)
}

#[test]
fn no_globs_allows_everything() {
    assert!(allowed("/r", "/r/anything.bin", &[]));
}

#[test]
fn a_basename_glob_matches_files_at_any_depth() {
    assert!(allowed("/r", "/r/src/a.rs", &["*.rs"]));
    assert!(!allowed("/r", "/r/src/a.txt", &["*.rs"]));
}

#[test]
fn negative_only_globs_exclude_matches_and_allow_the_rest() {
    assert!(!allowed("/r", "/r/a.txt", &["!*.txt"]));
    assert!(allowed("/r", "/r/a.rs", &["!*.txt"]));
}

#[test]
fn a_glob_with_a_slash_is_matched_against_the_root_relative_path() {
    assert!(allowed("/r", "/r/src/a.rs", &["src/*.rs"]));
    assert!(!allowed("/r", "/r/src/sub/a.rs", &["src/*.rs"]));
    assert!(!allowed("/r", "/r/other/a.rs", &["src/*.rs"]));
}

#[test]
fn a_negative_glob_beats_a_positive_one() {
    assert!(!allowed("/r", "/r/a.rs", &["*.rs", "!a.rs"]));
    assert!(allowed("/r", "/r/b.rs", &["*.rs", "!a.rs"]));
}

#[test]
fn any_one_positive_glob_is_enough() {
    assert!(allowed("/r", "/r/Cargo.toml", &["*.rs", "*.toml"]));
    assert!(!allowed("/r", "/r/README.md", &["*.rs", "*.toml"]));
}

#[test]
fn a_path_outside_the_root_still_matches_basename_globs() {
    assert!(allowed("/x", "/y/a.rs", &["*.rs"]));
}

#[test]
fn dot_slash_roots_are_normalised() {
    assert!(allowed(".", "./src/a.rs", &["src/*.rs"]));
    assert!(!allowed(".", "./lib/a.rs", &["src/*.rs"]));
}

// ---- truncate_line / format_path ----------------------------------------------------------

#[test]
fn truncate_line_zero_means_unlimited() {
    assert_eq!(truncate_line("abcdef", 0), "abcdef");
}

#[test]
fn truncate_line_leaves_short_and_exact_lines_alone() {
    assert_eq!(truncate_line("abc", 10), "abc");
    assert_eq!(truncate_line("abc", 3), "abc");
    assert_eq!(truncate_line("", 5), "");
}

#[test]
fn truncate_line_marks_cut_lines_with_an_ellipsis() {
    assert_eq!(truncate_line("abcd", 3), "abc…");
    assert_eq!(truncate_line("ab", 1), "a…");
}

#[test]
fn truncate_line_counts_characters_not_bytes() {
    assert_eq!(truncate_line("ééééé", 3), "ééé…");
    assert_eq!(truncate_line("ééé", 3), "ééé");
}

#[test]
fn format_path_strips_one_leading_dot_slash_only() {
    assert_eq!(format_path(Path::new("./a/b")), "a/b");
    assert_eq!(format_path(Path::new("a/b")), "a/b");
    assert_eq!(format_path(Path::new("/abs/x")), "/abs/x");
    assert_eq!(format_path(Path::new("../x")), "../x");
    assert_eq!(format_path(Path::new(".hidden")), ".hidden");
}

// ---- compile_regex ------------------------------------------------------------------------

#[test]
fn fixed_strings_are_escaped() {
    let re = compile_regex(&GrepOptions { fixed_strings: true, ..pattern_opts("a.c") }).unwrap();
    assert!(re.is_match("a.c"));
    assert!(!re.is_match("abc"));
}

#[test]
fn regexes_are_case_sensitive_by_default() {
    let re = compile_regex(&pattern_opts("hello")).unwrap();
    assert!(re.is_match("hello"));
    assert!(!re.is_match("HELLO"));
}

#[test]
fn ignore_case_applies_to_regexes_and_fixed_strings() {
    let re = compile_regex(&GrepOptions { ignore_case: true, ..pattern_opts("hello") }).unwrap();
    assert!(re.is_match("HeLLo"));
    let re = compile_regex(&GrepOptions { ignore_case: true, fixed_strings: true, ..pattern_opts("a.c") }).unwrap();
    assert!(re.is_match("A.C"));
    assert!(!re.is_match("ABC"));
}

#[test]
fn invalid_regex_error_names_the_pattern() {
    let err = compile_regex(&pattern_opts("(")).unwrap_err();
    assert!(err.contains("invalid pattern `(`"), "{err}");
}

// ---- file discovery -----------------------------------------------------------------------

fn tree(dir: &Path) {
    for (name, body) in [
        ("a.txt", "x"),
        ("z.txt", "x"),
        (".env", "x"),
        ("sub/b.txt", "x"),
        ("target/t.txt", "x"),
        ("node_modules/n.txt", "x"),
        (".git/g.txt", "x"),
        (".hidden/h.txt", "x"),
    ] {
        write(dir, name, body);
    }
}

#[test]
fn walk_dir_skips_build_and_hidden_directories_but_not_hidden_files() {
    let s = scratch_dir("grep", "walk");
    tree(&s);
    let mut files = Vec::new();
    walk_dir(&s, false, &mut files);
    assert_eq!(names(&s, files), [".env", "a.txt", "sub/b.txt", "z.txt"]);
}

#[test]
fn walk_dir_with_no_ignore_visits_everything_in_sorted_order() {
    let s = scratch_dir("grep", "walk_all");
    tree(&s);
    let mut files = Vec::new();
    walk_dir(&s, true, &mut files);
    assert_eq!(
        names(&s, files),
        [".env", ".git/g.txt", ".hidden/h.txt", "a.txt", "node_modules/n.txt", "sub/b.txt", "target/t.txt", "z.txt"]
    );
}

#[test]
fn walk_dir_on_a_missing_directory_yields_nothing() {
    let s = scratch_dir("grep", "walk_missing");
    let mut files = Vec::new();
    walk_dir(&s.join("nope"), false, &mut files);
    assert!(files.is_empty());
}

#[test]
fn git_ls_files_is_none_outside_a_repository() {
    let s = scratch_dir("grep", "no_git");
    assert!(git_ls_files(&s).is_none());
}

#[test]
fn git_ls_files_lists_untracked_files_but_not_ignored_ones() {
    let s = scratch_dir("grep", "git_list");
    git(&s, &["init", "-q"]);
    write(&s, ".gitignore", "ignored.txt\n");
    write(&s, "new.txt", "x");
    write(&s, "ignored.txt", "x");
    let files = names(&s, git_ls_files(&s).unwrap());
    assert!(files.contains(&"new.txt".to_string()), "{files:?}");
    assert!(!files.contains(&"ignored.txt".to_string()), "{files:?}");
}

#[test]
fn git_ls_files_drops_tracked_files_deleted_from_disk() {
    let s = scratch_dir("grep", "git_deleted");
    git(&s, &["init", "-q"]);
    write(&s, "gone.txt", "x");
    git(&s, &["add", "gone.txt"]);
    fs::remove_file(s.join("gone.txt")).unwrap();
    assert!(names(&s, git_ls_files(&s).unwrap()).is_empty());
}

#[test]
fn collect_files_ignores_paths_that_do_not_exist() {
    let s = scratch_dir("grep", "collect_missing");
    let opts = GrepOptions { paths: vec![s.join("nope")], ..pattern_opts("x") };
    assert!(collect_files(&opts).is_empty());
}

#[test]
fn collect_files_dedupes_overlapping_roots() {
    let s = scratch_dir("grep", "collect_dedupe");
    write(&s, "a.txt", "x");
    let opts = GrepOptions { paths: vec![s.clone(), s.clone(), s.join("a.txt")], ..pattern_opts("x") };
    assert_eq!(names(&s, collect_files(&opts)), ["a.txt"]);
}

// ---- search: matching ---------------------------------------------------------------------

#[test]
fn reports_one_based_line_numbers_for_each_match() {
    let s = scratch_dir("grep", "lineno");
    write(&s, "a.txt", "x\nhit\ny\nhit\n");
    let (found, out) = search(&["hit"], &s);
    assert!(found);
    assert_eq!(out, "a.txt:2:hit\na.txt:4:hit\n");
}

#[test]
fn files_are_reported_in_sorted_order() {
    let s = scratch_dir("grep", "sorted");
    write(&s, "b.txt", "hit\n");
    write(&s, "a.txt", "hit\n");
    let (_, out) = search(&["hit"], &s);
    assert_eq!(out, "a.txt:1:hit\nb.txt:1:hit\n");
}

#[test]
fn regex_alternation_and_anchors_work() {
    let s = scratch_dir("grep", "regex");
    write(&s, "a.txt", "foo\nbar\nxfoo\nbaz\n");
    let (_, out) = search(&["^(foo|bar)$"], &s);
    assert_eq!(out, "a.txt:1:foo\na.txt:2:bar\n");
}

#[test]
fn matching_is_per_line() {
    let s = scratch_dir("grep", "perline");
    write(&s, "a.txt", "foo\nbar\n");
    let (found, _) = search(&["foo.bar"], &s);
    assert!(!found);
}

#[test]
fn colons_in_content_are_preserved() {
    let s = scratch_dir("grep", "colons");
    write(&s, "a.txt", "a:b:c hit\n");
    let (_, out) = search(&["hit"], &s);
    assert_eq!(out, "a.txt:1:a:b:c hit\n");
}

#[test]
fn crlf_line_endings_are_stripped_before_matching() {
    let s = scratch_dir("grep", "crlf");
    write(&s, "a.txt", "end\r\nnext\r\n");
    let (found, out) = search(&["end$"], &s);
    assert!(found);
    assert_eq!(out, "a.txt:1:end\n");
}

#[test]
fn a_last_line_without_a_trailing_newline_is_searched() {
    let s = scratch_dir("grep", "no_eol");
    write(&s, "a.txt", "a\nneedle");
    let (_, out) = search(&["needle"], &s);
    assert_eq!(out, "a.txt:2:needle\n");
}

#[test]
fn an_empty_file_has_no_matches() {
    let s = scratch_dir("grep", "empty_file");
    write(&s, "a.txt", "");
    assert!(!search(&["x"], &s).0);
}

#[test]
fn invalid_utf8_is_decoded_lossily() {
    let s = scratch_dir("grep", "lossy");
    fs::write(s.join("a.txt"), b"caf\xe9 match\n").unwrap();
    let (found, out) = search(&["match"], &s);
    assert!(found);
    assert!(out.contains("match"), "{out}");
}

#[test]
fn binary_detection_only_probes_the_first_8_kib() {
    let s = scratch_dir("grep", "probe");
    let mut bytes = b"match\n".to_vec();
    bytes.extend(vec![b'x'; 9000]);
    bytes.push(0);
    fs::write(s.join("late_nul.dat"), bytes).unwrap();
    let (found, out) = search(&["match"], &s);
    assert!(found, "a NUL past the probe window does not make a file binary");
    assert!(out.starts_with("late_nul.dat:1:match"), "{out}");
}

#[test]
fn binary_files_are_skipped_in_every_output_mode() {
    let s = scratch_dir("grep", "binary_modes");
    fs::write(s.join("bin.dat"), b"needle\x00").unwrap();
    for flag in ["-l", "-c", "-q"] {
        let (found, out) = search(&[flag, "needle"], &s);
        assert!(!found && out.is_empty(), "{flag}: {out}");
    }
}

#[test]
fn an_empty_pattern_matches_every_line() {
    let s = scratch_dir("grep", "empty_pattern");
    write(&s, "a.txt", "a\nb\n");
    let (found, out) = search(&["-e", ""], &s);
    assert!(found);
    assert_eq!(out, "a.txt:1:a\na.txt:2:b\n");
}

#[test]
fn fixed_strings_do_not_treat_metacharacters_as_regex() {
    let s = scratch_dir("grep", "fixed");
    write(&s, "a.txt", "abc\na.c\n");
    let (_, out) = search(&["-F", "a.c"], &s);
    assert_eq!(out, "a.txt:2:a.c\n");
}

#[test]
fn a_fixed_string_may_be_an_invalid_regex() {
    let s = scratch_dir("grep", "fixed_paren");
    write(&s, "a.txt", "f(x)\n");
    assert!(search(&["-F", "("], &s).0);

    let mut opts = pattern_opts("(");
    opts.paths = vec![s.clone()];
    assert!(run_to_writer(&opts, &mut Vec::new()).is_err());
}

#[test]
fn ignore_case_combines_with_fixed_strings() {
    let s = scratch_dir("grep", "ifixed");
    write(&s, "a.txt", "A.C\nabc\n");
    let (_, out) = search(&["-iF", "a.c"], &s);
    assert_eq!(out, "a.txt:1:A.C\n");
}

#[test]
fn ignore_case_is_unicode_aware() {
    let s = scratch_dir("grep", "unicode_case");
    write(&s, "a.txt", "ÉCOLE\n");
    assert!(search(&["-i", "école"], &s).0);
    assert!(!search(&["école"], &s).0);
}

// ---- search: paths ------------------------------------------------------------------------

#[test]
fn a_missing_path_is_simply_no_match() {
    let s = scratch_dir("grep", "missing_path");
    let mut opts = pattern_opts("x");
    opts.paths = vec![s.join("nope")];
    let (found, out) = run_opts(&opts, &s);
    assert!(!found && out.is_empty());
}

#[test]
fn an_explicit_file_path_is_searched_and_shown_as_given() {
    let s = scratch_dir("grep", "explicit_file");
    write(&s, "a.txt", "hit\n");
    let mut opts = pattern_opts("hit");
    opts.paths = vec![s.join("a.txt")];
    let (found, out) = run_opts(&opts, &s);
    assert!(found);
    assert_eq!(out, "a.txt:1:hit\n");
}

#[test]
fn globs_also_filter_explicit_file_paths() {
    let s = scratch_dir("grep", "explicit_glob");
    write(&s, "a.txt", "hit\n");
    let mut opts = pattern_opts("hit");
    opts.paths = vec![s.join("a.txt")];
    opts.globs = vec!["*.md".to_string()];
    assert!(!run_opts(&opts, &s).0);
}

#[test]
fn the_same_file_reached_twice_is_reported_once() {
    let s = scratch_dir("grep", "dedupe");
    write(&s, "a.txt", "hit\n");
    let mut opts = pattern_opts("hit");
    opts.paths = vec![s.clone(), s.join("a.txt")];
    let (_, out) = run_opts(&opts, &s);
    assert_eq!(out, "a.txt:1:hit\n");
}

#[test]
fn outside_git_build_and_hidden_directories_are_skipped() {
    let s = scratch_dir("grep", "skip_dirs");
    write(&s, "visible.txt", "needle\n");
    write(&s, "target/t.txt", "needle\n");
    write(&s, "node_modules/n.txt", "needle\n");
    write(&s, ".hidden/h.txt", "needle\n");
    let (_, out) = search(&["needle"], &s);
    assert_eq!(out, "visible.txt:1:needle\n");
}

#[test]
fn no_ignore_includes_build_and_hidden_directories() {
    let s = scratch_dir("grep", "no_ignore_dirs");
    write(&s, "visible.txt", "needle\n");
    write(&s, "target/t.txt", "needle\n");
    write(&s, ".hidden/h.txt", "needle\n");
    let (_, out) = search(&["--no-ignore", "needle"], &s);
    assert_eq!(out, ".hidden/h.txt:1:needle\ntarget/t.txt:1:needle\nvisible.txt:1:needle\n");
}

#[test]
fn hidden_files_are_searched_by_default() {
    let s = scratch_dir("grep", "hidden_file");
    write(&s, ".env", "SECRET=1\n");
    let (found, out) = search(&["SECRET"], &s);
    assert!(found);
    assert_eq!(out, ".env:1:SECRET=1\n");
}

// ---- search: git --------------------------------------------------------------------------

#[test]
fn a_gitignored_directory_is_skipped() {
    let s = scratch_dir("grep", "git_dir_rule");
    git(&s, &["init", "-q"]);
    write(&s, ".gitignore", "build/\n");
    write(&s, "build/out.txt", "needle\n");
    write(&s, "src/a.txt", "needle\n");
    let (_, out) = search(&["needle"], &s);
    assert_eq!(out, "src/a.txt:1:needle\n");
}

#[test]
fn untracked_but_not_ignored_files_are_searched() {
    let s = scratch_dir("grep", "git_untracked");
    git(&s, &["init", "-q"]);
    write(&s, "fresh.txt", "needle\n");
    assert!(search(&["needle"], &s).0);
}

#[test]
fn a_tracked_file_deleted_from_disk_is_skipped_without_error() {
    let s = scratch_dir("grep", "git_gone");
    git(&s, &["init", "-q"]);
    write(&s, "gone.txt", "needle\n");
    write(&s, "kept.txt", "needle\n");
    git(&s, &["add", "gone.txt", "kept.txt"]);
    fs::remove_file(s.join("gone.txt")).unwrap();
    let (_, out) = search(&["needle"], &s);
    assert_eq!(out, "kept.txt:1:needle\n");
}

#[test]
fn searching_a_subdirectory_of_a_repo_stays_inside_it() {
    let s = scratch_dir("grep", "git_subdir");
    git(&s, &["init", "-q"]);
    write(&s, "top.txt", "needle\n");
    write(&s, "sub/in.txt", "needle\n");
    let sub = s.join("sub");
    let mut opts = pattern_opts("needle");
    opts.paths = vec![sub];
    let (_, out) = run_opts(&opts, &s);
    assert_eq!(out, "sub/in.txt:1:needle\n");
}

// ---- search: globs ------------------------------------------------------------------------

#[test]
fn several_positive_globs_are_ored() {
    let s = scratch_dir("grep", "glob_or");
    write(&s, "a.rs", "hit\n");
    write(&s, "b.toml", "hit\n");
    write(&s, "c.md", "hit\n");
    let (_, out) = search(&["-g", "*.rs", "-g", "*.toml", "hit"], &s);
    assert_eq!(out, "a.rs:1:hit\nb.toml:1:hit\n");
}

#[test]
fn an_exclude_only_glob_keeps_everything_else() {
    let s = scratch_dir("grep", "glob_exclude");
    write(&s, "a.rs", "hit\n");
    write(&s, "b.md", "hit\n");
    let (_, out) = search(&["-g", "!*.md", "hit"], &s);
    assert_eq!(out, "a.rs:1:hit\n");
}

#[test]
fn globs_are_case_sensitive() {
    let s = scratch_dir("grep", "glob_case");
    write(&s, "a.rs", "hit\n");
    assert!(!search(&["-g", "*.RS", "hit"], &s).0);
}

#[test]
fn a_directory_glob_limits_the_search_to_that_directory() {
    let s = scratch_dir("grep", "glob_dir");
    write(&s, "src/a.rs", "hit\n");
    write(&s, "lib/b.rs", "hit\n");
    let (_, out) = search(&["-g", "src/**", "hit"], &s);
    assert_eq!(out, "src/a.rs:1:hit\n");
}

#[test]
fn the_equals_form_of_glob_works() {
    let s = scratch_dir("grep", "glob_equals");
    write(&s, "a.rs", "hit\n");
    write(&s, "b.txt", "hit\n");
    let (_, out) = search(&["--glob=*.rs", "hit"], &s);
    assert_eq!(out, "a.rs:1:hit\n");
}

#[test]
fn doublestar_globs_match_files_at_the_root_and_deep_down() {
    let s = scratch_dir("grep", "glob_deep");
    write(&s, "top.rs", "hit\n");
    write(&s, "a/b/c/deep.rs", "hit\n");
    write(&s, "a/b/skip.txt", "hit\n");
    let (_, out) = search(&["-g", "**/*.rs", "hit"], &s);
    assert_eq!(out, "a/b/c/deep.rs:1:hit\ntop.rs:1:hit\n");
}

// ---- search: caps and truncation ----------------------------------------------------------

fn hit_lines(out: &str) -> usize {
    out.lines().filter(|l| l.contains(":hit")).count()
}

#[test]
fn the_per_file_cap_applies_to_each_file_separately() {
    let s = scratch_dir("grep", "cap_each");
    write(&s, "a.txt", "hit\nhit\n");
    write(&s, "b.txt", "hit\nhit\n");
    let (_, out) = search(&["-m", "1", "hit"], &s);
    assert!(out.starts_with("a.txt:1:hit\nb.txt:1:hit\n"), "{out}");
    assert!(out.contains("showing 2 of 4 matches across 2 files"), "{out}");
}

#[test]
fn the_default_per_file_cap_is_twenty() {
    let s = scratch_dir("grep", "cap_default");
    write(&s, "a.txt", &"hit\n".repeat(30));
    let (_, out) = search(&["hit"], &s);
    assert_eq!(hit_lines(&out), 20);
    assert!(out.contains("showing 20 of 30 matches across 1 files"), "{out}");
}

#[test]
fn the_default_total_cap_is_one_hundred() {
    let s = scratch_dir("grep", "cap_total");
    for i in 0..10 {
        write(&s, &format!("f{i}.txt"), &"hit\n".repeat(15));
    }
    let (_, out) = search(&["hit"], &s);
    assert_eq!(hit_lines(&out), 100);
    assert!(out.contains("showing 100 of 150 matches across 10 files"), "{out}");
}

#[test]
fn the_total_cap_can_cut_a_file_short() {
    let s = scratch_dir("grep", "cap_partial");
    write(&s, "a.txt", "hit\nhit\nhit\n");
    write(&s, "b.txt", "hit\nhit\nhit\n");
    let (_, out) = search(&["-m", "0", "--max-total", "4", "hit"], &s);
    assert_eq!(hit_lines(&out), 4);
    assert!(out.contains("b.txt:1:hit") && !out.contains("b.txt:2:hit"), "{out}");
    assert!(out.contains("showing 4 of 6 matches across 2 files"), "{out}");
}

#[test]
fn zero_means_unlimited_for_both_caps() {
    let s = scratch_dir("grep", "cap_unlimited");
    write(&s, "a.txt", &"hit\n".repeat(150));
    let (_, out) = search(&["-m", "0", "--max-total", "0", "hit"], &s);
    assert_eq!(hit_lines(&out), 150);
    assert!(!out.contains("truncated"), "{out}");
}

#[test]
fn count_mode_reports_every_match_regardless_of_the_per_file_cap() {
    let s = scratch_dir("grep", "count_cap");
    write(&s, "a.txt", &"hit\n".repeat(30));
    let (_, out) = search(&["-c", "hit"], &s);
    assert_eq!(out, "a.txt:30\n");
}

#[test]
fn files_with_matches_lists_a_file_once_whatever_the_per_file_cap() {
    let s = scratch_dir("grep", "list_once");
    write(&s, "a.txt", &"hit\n".repeat(5));
    let (_, out) = search(&["-l", "-m", "1", "hit"], &s);
    assert_eq!(out, "a.txt\n");
}

#[test]
fn files_with_matches_stops_at_the_total_cap() {
    let s = scratch_dir("grep", "list_cap");
    for name in ["a.txt", "b.txt", "c.txt"] {
        write(&s, name, "hit\n");
    }
    let (_, out) = search(&["-l", "--max-total", "2", "hit"], &s);
    assert!(out.starts_with("a.txt\nb.txt\n"), "{out}");
    assert!(!out.contains("c.txt"), "{out}");
    assert!(out.contains("showing 2 of 3 matches across 3 files"), "{out}");
}

#[test]
fn count_mode_stops_at_the_total_cap() {
    let s = scratch_dir("grep", "count_total");
    for name in ["a.txt", "b.txt", "c.txt"] {
        write(&s, name, "hit\n");
    }
    let (_, out) = search(&["-c", "--max-total", "2", "hit"], &s);
    assert!(out.starts_with("a.txt:1\nb.txt:1\n"), "{out}");
    assert!(!out.contains("c.txt:"), "{out}");
    assert!(out.contains("truncated"), "{out}");
}

#[test]
fn quiet_prints_nothing_and_reports_whether_anything_matched() {
    let s = scratch_dir("grep", "quiet");
    write(&s, "a.txt", "needle\n");
    let (found, out) = search(&["-q", "needle"], &s);
    assert!(found && out.is_empty());
    let (found, out) = search(&["-q", "absent"], &s);
    assert!(!found && out.is_empty());
    let (found, out) = search(&["-q", "-l", "needle"], &s);
    assert!(found && out.is_empty());
}

#[test]
fn the_default_line_cap_is_240_characters() {
    let s = scratch_dir("grep", "line_default");
    write(&s, "a.txt", &format!("hit{}\n", "a".repeat(300)));
    let (_, out) = search(&["hit"], &s);
    let content = out.trim_end().strip_prefix("a.txt:1:").unwrap();
    assert_eq!(content.chars().count(), 241, "240 characters plus the ellipsis");
    assert!(content.ends_with('…'));
}

#[test]
fn max_line_zero_keeps_long_lines_whole() {
    let s = scratch_dir("grep", "line_unlimited");
    write(&s, "a.txt", &format!("hit{}\n", "a".repeat(500)));
    let (_, out) = search(&["--max-line", "0", "hit"], &s);
    assert_eq!(out.trim_end().strip_prefix("a.txt:1:").unwrap().chars().count(), 503);
    assert!(!out.contains('…'));
}

// ---- search: context ----------------------------------------------------------------------

#[test]
fn after_context_alone() {
    let s = scratch_dir("grep", "ctx_after");
    write(&s, "a.txt", "1\nhit\n3\n4\n");
    let (_, out) = search(&["-A", "1", "hit"], &s);
    assert_eq!(out, "a.txt:2:hit\na.txt-3-3\n");
}

#[test]
fn before_context_alone() {
    let s = scratch_dir("grep", "ctx_before");
    write(&s, "a.txt", "1\nhit\n3\n");
    let (_, out) = search(&["-B", "1", "hit"], &s);
    assert_eq!(out, "a.txt-1-1\na.txt:2:hit\n");
}

#[test]
fn overlapping_context_windows_merge_without_a_separator() {
    let s = scratch_dir("grep", "ctx_merge");
    write(&s, "a.txt", "a\nhit\nb\nhit\nc\n");
    let (_, out) = search(&["-C", "1", "hit"], &s);
    assert_eq!(out, "a.txt-1-a\na.txt:2:hit\na.txt-3-b\na.txt:4:hit\na.txt-5-c\n");
}

#[test]
fn distant_context_windows_are_separated_by_a_dashed_line() {
    let s = scratch_dir("grep", "ctx_gap");
    write(&s, "a.txt", "hit\nx\nx\nx\nhit\n");
    let (_, out) = search(&["-C", "1", "hit"], &s);
    assert_eq!(out, "a.txt:1:hit\na.txt-2-x\n--\na.txt-4-x\na.txt:5:hit\n");
}

#[test]
fn context_is_clamped_at_the_file_edges() {
    let s = scratch_dir("grep", "ctx_edges");
    write(&s, "a.txt", "hit\nb\n");
    let (_, out) = search(&["-B", "5", "-A", "5", "hit"], &s);
    assert_eq!(out, "a.txt:1:hit\na.txt-2-b\n");
}

#[test]
fn context_lines_are_truncated_like_match_lines() {
    let s = scratch_dir("grep", "ctx_trunc");
    write(&s, "a.txt", &format!("hit\n{}\n", "z".repeat(300)));
    let (_, out) = search(&["--max-line", "10", "-A", "1", "hit"], &s);
    assert_eq!(out, "a.txt:1:hit\na.txt-2-zzzzzzzzzz…\n");
}
