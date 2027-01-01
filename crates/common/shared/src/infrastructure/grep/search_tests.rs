//! Helper and end-to-end search tests for `kael-grep`.

use super::files::{collect_files, git_ls_files, walk};
use super::*;
use kael_testkit::scratch_dir::scratch_dir;
use std::process::Command;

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
    let found = run_to_writer(opts, &mut buf).unwrap().found;
    let raw = String::from_utf8(buf).unwrap();
    let prefix_native = format!("{}{}", strip.display(), std::path::MAIN_SEPARATOR);
    let prefix_slash = format!("{}/", strip.display());
    let mut out = String::with_capacity(raw.len());
    for piece in raw.split_inclusive('\n') {
        let (line, nl) = piece.strip_suffix('\n').map_or((piece, ""), |l| (l, "\n"));
        let line = line.strip_prefix(&prefix_native).or_else(|| line.strip_prefix(&prefix_slash)).unwrap_or(line);
        if let Some((path, rest)) = line.split_once(':') {
            out.push_str(&path.replace('\\', "/"));
            out.push(':');
            out.push_str(rest);
        } else if let Some((path, rest)) = line.split_once('-') {
            if path.contains('\\') {
                out.push_str(&path.replace('\\', "/"));
                out.push('-');
                out.push_str(rest);
            } else {
                out.push_str(line);
            }
        } else {
            out.push_str(&line.replace('\\', "/"));
        }
        out.push_str(nl);
    }
    (found, out)
}

fn outcome(args: &[&str], paths: &[&Path]) -> Outcome {
    let opts = GrepOptions { paths: paths.iter().map(PathBuf::from).collect(), ..parsed(args) };
    run_to_writer(&opts, &mut Vec::new()).unwrap()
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

fn names(root: &Path, files: impl IntoIterator<Item = PathBuf>) -> Vec<String> {
    files.into_iter().map(|f| f.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")).collect()
}

fn pattern_opts(pattern: &str) -> GrepOptions {
    GrepOptions { patterns: vec![pattern.to_string()], ..GrepOptions::default() }
}

fn compile_one(opts: &GrepOptions) -> Result<Regex, String> {
    compile_regexes(opts).map(|mut regexes| regexes.remove(0))
}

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

#[test]
fn fixed_strings_are_escaped() {
    let re = compile_one(&GrepOptions { fixed_strings: true, ..pattern_opts("a.c") }).unwrap();
    assert!(re.is_match("a.c"));
    assert!(!re.is_match("abc"));
}

#[test]
fn regexes_are_case_sensitive_by_default() {
    let re = compile_one(&pattern_opts("hello")).unwrap();
    assert!(re.is_match("hello"));
    assert!(!re.is_match("HELLO"));
}

#[test]
fn ignore_case_applies_to_regexes_and_fixed_strings() {
    let re = compile_one(&GrepOptions { ignore_case: true, ..pattern_opts("hello") }).unwrap();
    assert!(re.is_match("HeLLo"));
    let re = compile_one(&GrepOptions { ignore_case: true, fixed_strings: true, ..pattern_opts("a.c") }).unwrap();
    assert!(re.is_match("A.C"));
    assert!(!re.is_match("ABC"));
}

#[test]
fn invalid_regex_error_names_the_pattern() {
    let err = compile_one(&pattern_opts("(")).unwrap_err();
    assert!(err.contains("invalid pattern `(`"), "{err}");
}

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
    let files = walk(&s, false).files;
    assert_eq!(names(&s, files), [".env", "a.txt", "sub/b.txt", "z.txt"]);
}

#[test]
fn walk_dir_with_no_ignore_visits_everything_in_sorted_order() {
    let s = scratch_dir("grep", "walk_all");
    tree(&s);
    let files = walk(&s, true).files;
    assert_eq!(
        names(&s, files),
        [".env", ".git/g.txt", ".hidden/h.txt", "a.txt", "node_modules/n.txt", "sub/b.txt", "target/t.txt", "z.txt"]
    );
}

#[test]
fn walk_dir_on_a_missing_directory_is_an_error() {
    let s = scratch_dir("grep", "walk_missing");
    let found = walk(&s.join("nope"), false);
    assert!(found.files.is_empty());
    assert_eq!(found.errors.len(), 1, "{found:?}");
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
    let files = names(&s, git_ls_files(&s).unwrap().files);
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
    assert!(names(&s, git_ls_files(&s).unwrap().files).is_empty());
}

#[test]
fn collect_files_reports_paths_that_do_not_exist() {
    let s = scratch_dir("grep", "collect_missing");
    let opts = GrepOptions { paths: vec![s.join("nope")], ..pattern_opts("x") };
    let listing = collect_files(&opts, &s).unwrap();
    assert!(listing.files.is_empty());
    assert_eq!(listing.errors.len(), 1, "{:?}", listing.errors);
}

#[test]
fn collect_files_dedupes_overlapping_roots() {
    let s = scratch_dir("grep", "collect_dedupe");
    write(&s, "a.txt", "x");
    let opts = GrepOptions { paths: vec![s.clone(), s.clone(), s.join("a.txt")], ..pattern_opts("x") };
    assert_eq!(names(&s, collect_files(&opts, &s).unwrap().files), ["a.txt"]);
}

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
fn a_match_in_a_binary_file_counts_and_is_not_printed() {
    let s = scratch_dir("grep", "binary_modes");
    fs::write(s.join("bin.dat"), b"needle\x00").unwrap();
    for flag in ["-l", "-c", "-q"] {
        let (found, out) = search(&[flag, "needle"], &s);
        assert!(found && out.is_empty(), "{flag}: {out}");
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

#[test]
fn a_missing_path_is_an_error_and_the_rest_is_still_searched() {
    let s = scratch_dir("grep", "missing_path");
    write(&s, "a.txt", "x\n");
    let missing = outcome(&["x"], &[&s.join("nope")]);
    assert!(!missing.found && missing.errors[0].contains("nope"), "{missing:?}");
    assert_eq!((missing.exit_code(false), missing.exit_code(true)), (2, 2));

    let partly = outcome(&["x"], &[&s.join("nope"), &s]);
    assert!(partly.found && partly.errors.len() == 1, "{partly:?}");
    assert_eq!((partly.exit_code(false), partly.exit_code(true)), (2, 0));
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

#[test]
fn a_line_matches_any_of_several_patterns() {
    let s = scratch_dir("grep", "many_patterns");
    write(&s, "a.txt", "foo\nbar\nbaz\nfoo bar\n");
    let (_, out) = search(&["-e", "foo", "-e", "bar"], &s);
    assert_eq!(out, "a.txt:1:foo\na.txt:2:bar\na.txt:4:foo bar\n");
    let (_, out) = search(&["-F", "-i", "-e", "FOO", "-e", "("], &s);
    assert_eq!(out, "a.txt:1:foo\na.txt:4:foo bar\n");
    assert!(compile_regexes(&parsed(&["-e", "ok", "-e", "("])).unwrap_err().contains("invalid pattern `(`"));
}

#[test]
fn an_ignored_folder_is_searched_when_it_is_named() {
    let s = scratch_dir("grep", "named_ignored");
    git(&s, &["init", "-q"]);
    write(&s, ".gitignore", "gen/\n*.log\n");
    write(&s, "gen/deep/a.txt", "hit\n");
    write(&s, "src/b.txt", "hit\n");
    write(&s, "src/c.log", "hit\n");
    write(&s, "gen/kept.txt", "hit\n");
    git(&s, &["add", "-f", "gen/kept.txt"]);
    let listed = |folder: &str| names(&s, git_ls_files(&s.join(folder)).unwrap().files);
    let mut gen = listed("gen");
    gen.sort();
    assert_eq!(gen, ["gen/deep/a.txt", "gen/kept.txt"], "also when git tracks a file in it");
    assert_eq!(listed("gen/deep"), ["gen/deep/a.txt"]);
    assert_eq!(listed("src"), ["src/b.txt"], "an ignored file stays out of a folder that is not ignored");
    assert!(!listed("").contains(&"gen/deep/a.txt".to_string()));
}

#[test]
fn a_search_of_no_files_is_an_error_and_not_a_lack_of_matches() {
    let s = scratch_dir("grep", "nothing_searched");
    git(&s, &["init", "-q"]);
    write(&s, "src/a.txt", "hit\n");
    write(&s, "gen/.gitignore", "*\n");
    write(&s, "gen/b.txt", "hit\n");
    let globbed = outcome(&["hit", "-g", "*.rs"], &[&s]);
    assert!(globbed.errors[0].contains("no file fits the -g globs"), "{globbed:?}");
    let ignored = outcome(&["hit"], &[&s.join("gen")]);
    assert!(ignored.errors[0].contains("no files were searched") && ignored.notes[0].contains("--no-ignore"), "{ignored:?}");
    assert_eq!((globbed.exit_code(false), ignored.exit_code(false)), (2, 2));
    assert_eq!(outcome(&["absent"], &[&s.join("src")]).exit_code(false), 1);
}

#[test]
fn a_nested_repository_is_named_and_not_searched() {
    let s = scratch_dir("grep", "nested_repo");
    git(&s, &["init", "-q"]);
    write(&s, "a.txt", "hit\n");
    write(&s, "nested/b.txt", "hit\n");
    git(&s.join("nested"), &["init", "-q"]);
    let whole = outcome(&["hit"], &[&s]);
    assert!(whole.notes.len() == 1 && whole.notes[0].contains("nested"), "{whole:?}");
    assert!(outcome(&["hit", "-g", "!nested"], &[&s]).notes.is_empty());
    assert!(outcome(&["hit"], &[&s.join("nested")]).found);
}

#[test]
fn a_binary_file_with_a_match_is_mentioned() {
    let s = scratch_dir("grep", "binary_match");
    fs::write(s.join("bin.dat"), b"x\nhit\x00").unwrap();
    fs::write(s.join("other.dat"), b"miss\x00").unwrap();
    for path in [&*s.join("bin.dat"), &s] {
        let noted = outcome(&["^HIT", "-i"], &[path]);
        assert!(noted.found && noted.notes.len() == 1, "{noted:?}");
        assert!(noted.notes[0].contains("bin.dat") && !noted.notes[0].contains("other"), "{noted:?}");
    }
    assert!(outcome(&["absent"], &[&s]).notes.is_empty());
}

#[test]
fn an_escaped_bar_without_a_match_gets_a_hint() {
    let s = scratch_dir("grep", "escaped_bar");
    write(&s, "a.txt", "foo\na|b\n");
    assert!(outcome(&[r"foo\|bar"], &[&s]).notes[0].contains("write `|`"));
    for quiet_case in [&[r"a\|b"][..], &["-F", r"foo\|bar"], &[r"x\\|y"], &["foo|bar"]] {
        assert!(outcome(quiet_case, &[&s]).notes.is_empty(), "{quiet_case:?}");
    }
}

#[test]
fn messages_cap_the_errors_and_drop_the_notes_of_a_quiet_search() {
    let many = Outcome { found: false, errors: (0..12).map(|n| format!("e{n}")).collect(), notes: vec!["n".into()] };
    let lines = many.messages(false);
    assert_eq!(lines.len(), 12);
    assert_eq!(lines[10..], ["2 more could not be searched", "note: n"]);
    assert_eq!(many.messages(true).len(), 11);
}

#[test]
fn a_place_is_relative_to_the_current_folder_only_below_it() {
    let s = scratch_dir("grep", "place");
    fs::create_dir_all(s.join("src")).unwrap();
    let place = |root: &str| files::place(Path::new(root), &s);
    assert_eq!(place("src"), Path::new("src"));
    assert_eq!(place("./src/../src/"), Path::new("src"));
    assert_eq!(place(&s.join("src").to_string_lossy()), Path::new("src"));
    assert_eq!(place("."), Path::new(""));
    assert_eq!(place(".."), Path::new(""));
}

#[cfg(unix)]
#[test]
fn links_to_folders_are_not_followed_and_never_loop() {
    use std::os::unix::fs::symlink;
    let outside = scratch_dir("grep", "link_outside");
    write(&outside, "secret.txt", "hit\n");
    let s = scratch_dir("grep", "link_loop");
    write(&s, "d/a.txt", "hit\n");
    symlink(".", s.join("d/self")).unwrap();
    symlink("..", s.join("d/up")).unwrap();
    for no_ignore in [false, true] {
        assert_eq!(names(&s, walk(&s, no_ignore).files), ["d/a.txt"]);
    }
    assert!(outcome(&["--no-ignore", "hit"], &[&s]).notes.is_empty(), "what the links lead to is searched anyway");

    symlink(&*outside, s.join("out")).unwrap();
    let noted = outcome(&["--no-ignore", "hit"], &[&s]);
    assert!(noted.notes.len() == 1 && noted.notes[0].contains("out"), "{noted:?}");
    assert!(outcome(&["hit"], &[&s.join("out")]).found, "a link that is named is searched");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_is_read_only_when_it_is_named() {
    use std::os::unix::fs::symlink;
    let outside = scratch_dir("grep", "link_file_outside");
    write(&outside, "secret.txt", "hit\n");
    let s = scratch_dir("grep", "link_file");
    git(&s, &["init", "-q"]);
    write(&s, "AGENTS.md", "hit\n");
    symlink("AGENTS.md", s.join("CLAUDE.md")).unwrap();
    symlink("gone", s.join("dangling")).unwrap();
    for flags in [&["hit"][..], &["--no-ignore", "hit"]] {
        let linked = outcome(flags, &[&s]);
        assert!(linked.found && linked.notes.is_empty(), "the file it leads to is searched: {linked:?}");
    }
    let only_link = outcome(&["hit", "-g", "CLAUDE.md"], &[&s]);
    assert!(only_link.exit_code(false) == 2 && only_link.notes[0].contains("CLAUDE.md"), "{only_link:?}");
    assert!(outcome(&["hit"], &[&s.join("CLAUDE.md")]).found);

    symlink(outside.join("secret.txt"), s.join("out.txt")).unwrap();
    fs::remove_file(s.join("AGENTS.md")).unwrap();
    write(&s, "b.txt", "x\n");
    let noted = outcome(&["hit"], &[&s]);
    assert!(!noted.found && noted.notes[0].contains("out.txt"), "{noted:?}");
    assert!(outcome(&["hit", "-g", "!out.txt"], &[&s]).notes.is_empty());
}

#[cfg(unix)]
#[test]
fn an_ignored_link_and_a_link_to_an_ignored_folder_are_mentioned() {
    let s = scratch_dir("grep", "link_ignored");
    git(&s, &["init", "-q"]);
    let outside = scratch_dir("grep", "link_ignored_outside");
    write(&outside, "a.js", "hit\n");
    write(&s, ".gitignore", "node_modules\n");
    std::os::unix::fs::symlink(&*outside, s.join("node_modules")).unwrap();
    for args in [&["hit"][..], &["hit", "-g", "*.js"]] {
        let noted = outcome(args, &[&s]);
        assert!(!noted.found && noted.notes[0].contains("node_modules"), "an ignored link: {noted:?}");
    }
    write(&s, ".gitignore", "gen/\n");
    write(&s, "gen/a.txt", "hit\n");
    std::os::unix::fs::symlink("gen", s.join("current")).unwrap();
    let noted = outcome(&["hit"], &[&s]);
    assert!(!noted.found && noted.notes[0].contains("current"), "{noted:?}");
}

/// Root reads everything, so the tests of what cannot be read have nothing to see there.
#[cfg(unix)]
fn closes(path: &Path, mode: u32) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    fs::read_dir(path).and_then(Iterator::collect::<io::Result<Vec<_>>>).is_err() || fs::metadata(path.join("a.txt")).is_err()
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_an_error_in_a_repository_and_outside() {
    let s = scratch_dir("grep", "unreadable");
    for (name, mode) in [("closed", 0o000), ("no_entry", 0o644)] {
        for in_git in [false, true] {
            let root = s.join(format!("{name}-{in_git}"));
            write(&root, "b.txt", "x\n");
            write(&root, "in/a.txt", "hit\n");
            if in_git {
                git(&root, &["init", "-q"]);
            }
            let closed = closes(&root.join("in"), mode);
            let result = outcome(&["hit"], &[&root]);
            closes(&root.join("in"), 0o755);
            assert!(!closed || (result.exit_code(false) == 2 && result.errors[0].contains("in")), "{name} {in_git}: {result:?}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_pipe_is_an_error_and_is_never_waited_for() {
    let s = scratch_dir("grep", "pipe");
    assert!(Command::new("mkfifo").arg(s.join("p")).status().unwrap().success());
    write(&s, "a.txt", "hit\n");
    assert!(outcome(&["hit"], &[&s.join("p")]).errors[0].contains("not a file or a folder"));
    assert!(outcome(&["hit"], &[&s]).errors.is_empty());
}

#[cfg(unix)]
#[test]
fn a_repository_cannot_have_a_search_run_its_file_monitor() {
    use std::os::unix::fs::PermissionsExt;
    let s = scratch_dir("grep", "fsmonitor");
    git(&s, &["init", "-q"]);
    write(&s, "a.txt", "hit\n");
    git(&s, &["add", "a.txt"]);
    write(&s, "monitor.sh", "#!/bin/sh\ntouch \"$(dirname \"$0\")/ran\"\n");
    fs::set_permissions(s.join("monitor.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    git(&s, &["config", "core.fsmonitor", &s.join("monitor.sh").to_string_lossy()]);
    assert!(outcome(&["hit"], &[&s]).found);
    assert!(!s.join("ran").exists());
}

#[test]
fn ignored_files_that_fit_a_glob_are_mentioned() {
    let s = scratch_dir("grep", "ignored_glob");
    git(&s, &["init", "-q"]);
    write(&s, ".gitignore", "*.log\n!kept.log\ngen/\n");
    write(&s, "kept.log", "x\n");
    write(&s, "sub/old.log", "hit\n");
    write(&s, "gen/new.log", "hit\n");
    let noted = outcome(&["hit", "-g", "*.log"], &[&s]);
    assert!(!noted.found && noted.notes[0].contains("old.log") && !noted.notes[0].contains("kept"), "{noted:?}");
    assert!(noted.notes[0].contains("gen"), "nothing matched, so a folder that is ignored whole counts too");

    write(&s, "src/a.txt", "hit\n");
    for quiet_case in [&["hit"][..], &["hit", "-g", "!*.md"], &["hit", "-g", "src/**"], &["hit", "--no-ignore", "-g", "*"]] {
        assert!(outcome(quiet_case, &[&s]).notes.is_empty(), "{quiet_case:?}");
    }
    let asked_for = outcome(&["hit", "-g", "src/**", "-g", "gen/**"], &[&s]);
    assert!(asked_for.found && asked_for.notes[0].contains("gen"), "{asked_for:?}");
    assert!(outcome(&["absent"], &[&s]).notes[0].contains("gen"));
    assert!(outcome(&["absent"], &[&s.join("src")]).notes.is_empty());
}

#[cfg(unix)]
#[test]
fn a_tracked_file_behind_a_link_is_not_read() {
    let outside = scratch_dir("grep", "behind_outside");
    write(&outside, "id", "hit\n");
    let s = scratch_dir("grep", "behind_link");
    git(&s, &["init", "-q"]);
    write(&s, "d/id", "x\n");
    write(&s, "a.txt", "x\n");
    git(&s, &["add", "."]);
    fs::remove_dir_all(s.join("d")).unwrap();
    std::os::unix::fs::symlink(&*outside, s.join("d")).unwrap();
    let noted = outcome(&["hit"], &[&s]);
    assert!(!noted.found && noted.notes[0].contains('d'), "{noted:?}");
}

#[test]
fn a_mark_at_the_start_of_utf8_text_is_not_part_of_its_first_line() {
    let s = scratch_dir("grep", "utf8_mark");
    write(&s, "a.cs", "\u{feff}using System;\n");
    assert_eq!(search(&["^using"], &s).1, "a.cs:1:using System;\n");
}

#[test]
fn build_and_hidden_folders_outside_git_are_mentioned() {
    let s = scratch_dir("grep", "skipped_folders");
    tree(&s);
    let noted = outcome(&["absent"], &[&s]);
    for (name, said) in [(".hidden", true), ("target", true), ("node_modules", true), (".git", false)] {
        assert_eq!(noted.notes[0].contains(name), said, "{name}: {noted:?}");
    }
    assert!(outcome(&["x"], &[&s.join("target")]).found);
}

#[test]
fn a_huge_context_is_the_whole_file() {
    let s = scratch_dir("grep", "ctx_huge");
    write(&s, "a.txt", "hit\nb\n");
    let most = usize::MAX.to_string();
    assert_eq!(search(&["-C", &most, "hit"], &s).1, "a.txt:1:hit\na.txt-2-b\n");
}

#[test]
fn utf16_text_is_searched() {
    let s = scratch_dir("grep", "utf16");
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    let little: Vec<u8> = units("\u{feff}é hit\r\n").iter().flat_map(|u| u.to_le_bytes()).collect();
    let big: Vec<u8> = units("\u{feff}x\nhit\n").iter().flat_map(|u| u.to_be_bytes()).collect();
    fs::write(s.join("a.txt"), little).unwrap();
    fs::write(s.join("b.txt"), big).unwrap();
    assert_eq!(search(&["hit"], &s).1, "a.txt:1:é hit\nb.txt:2:hit\n");
}

#[test]
fn a_pattern_over_two_lines_gets_a_hint() {
    let s = scratch_dir("grep", "two_lines");
    write(&s, "a.txt", "foo\nbar\n");
    for args in [&[r"foo\nbar"][..], &["foo\nbar"], &["-F", "foo\nbar"]] {
        assert!(outcome(args, &[&s]).notes[0].contains("two lines"), "{args:?}");
    }
    for args in [&["-F", r"foo\nbar"][..], &[r"x[^\n]*"]] {
        assert!(outcome(args, &[&s]).notes.is_empty(), "{args:?}");
    }
}
