//! Tests for the globs of `kael-grep`, on paths alone.

use super::*;

fn globs(raw: &[&str]) -> Globs {
    Globs::parse(&raw.iter().map(|g| g.to_string()).collect::<Vec<_>>()).unwrap()
}

fn error(raw: &str) -> String {
    Globs::parse(&[raw.to_string()]).err().unwrap_or_else(|| panic!("{raw} is accepted"))
}

fn glob_matches(glob: &str, path: &str) -> bool {
    Regex::new(&regex_source(glob, false).unwrap()).unwrap().is_match(path)
}

fn allowed(base: &str, inner: &str, raw: &[&str]) -> bool {
    globs(raw).allow(base, inner)
}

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
fn an_empty_glob_is_an_error() {
    assert!(!glob_matches("a", ""));
    for glob in ["", "!", "/"] {
        assert!(error(glob).contains("it is empty"), "{glob}");
    }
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

#[test]
fn no_globs_allows_everything() {
    assert!(allowed("", "anything.bin", &[]));
}

#[test]
fn a_basename_glob_matches_files_at_any_depth() {
    assert!(allowed("", "src/a.rs", &["*.rs"]));
    assert!(!allowed("", "src/a.txt", &["*.rs"]));
}

#[test]
fn negative_only_globs_exclude_matches_and_allow_the_rest() {
    assert!(!allowed("", "a.txt", &["!*.txt"]));
    assert!(allowed("", "a.rs", &["!*.txt"]));
}

#[test]
fn a_glob_with_a_slash_is_matched_against_the_root_relative_path() {
    assert!(allowed("", "src/a.rs", &["src/*.rs"]));
    assert!(!allowed("", "src/sub/a.rs", &["src/*.rs"]));
    assert!(!allowed("", "other/a.rs", &["src/*.rs"]));
}

#[test]
fn a_negative_glob_beats_a_positive_one() {
    assert!(!allowed("", "a.rs", &["*.rs", "!a.rs"]));
    assert!(allowed("", "b.rs", &["*.rs", "!a.rs"]));
}

#[test]
fn any_one_positive_glob_is_enough() {
    assert!(allowed("", "Cargo.toml", &["*.rs", "*.toml"]));
    assert!(!allowed("", "README.md", &["*.rs", "*.toml"]));
}

#[test]
fn braces_match_any_of_their_parts() {
    for name in ["a.ts", "a.tsx"] {
        assert!(glob_matches("*.{ts,tsx}", name), "{name}");
    }
    assert!(!glob_matches("*.{ts,tsx}", "a.rs"));
    assert!(!glob_matches("*.{ts,tsx}", "a.ts,tsx"));
    assert!(glob_matches("{src,tests/{unit,e2e}}/*.rs", "tests/e2e/a.rs"));
    assert!(glob_matches("a{,.test}.ts", "a.ts"));
    assert!(glob_matches("{**/x,y}.rs", "a/b/x.rs"));
    assert!(glob_matches("a,b}", "a,b}"), "outside braces they are ordinary characters");
}

#[test]
fn brackets_match_one_character_of_a_set() {
    assert!(glob_matches("*.[t]s", "a.ts"));
    assert!(glob_matches("[a-c]1", "b1") && !glob_matches("[a-c]1", "d1"));
    assert!(glob_matches("[!a-c]1", "d1") && !glob_matches("[!a-c]1", "b1"));
    assert!(glob_matches("[^a]1", "b1") && !glob_matches("[^a]1", "a1"));
    assert!(glob_matches("[]]", "]") && glob_matches("[!]]", "a") && !glob_matches("[!]]", "]"));
    assert!(glob_matches("[a-]", "-") && glob_matches("[&~^]", "^"));
    assert!(!glob_matches("a[!b]c", "a/c") && !glob_matches("a[.-0]c", "a/c"), "a class never matches a slash");
}

#[test]
fn a_backslash_makes_the_next_character_ordinary() {
    assert!(glob_matches(r"\[id\].ts", "[id].ts") && !glob_matches(r"\[id\].ts", "i.ts"));
    assert!(glob_matches(r"\*", "*") && !glob_matches(r"\*", "a"));
    assert!(!allowed("", "a.rs", &[r"\!a.rs"]) && allowed("", "!a.rs", &[r"\!a.rs"]));
}

#[test]
fn a_regex_character_is_ordinary_in_a_glob() {
    assert!(glob_matches("a+(b)|$.rs", "a+(b)|$.rs"));
    assert!(!glob_matches("a.rs", "axrs"));
}

#[test]
fn a_glob_that_cannot_be_read_is_an_error() {
    for (glob, why) in [("*.{ts,tsx", "`{` is never closed"), ("*.[ts", "`[` is never closed"), ("[]", "`[` is never closed"), ("[z-a]", "runs backwards"), ("a\\", "nothing follows")] {
        let message = error(glob);
        assert!(message.starts_with(&format!("invalid glob `{glob}`")) && message.contains(why), "{message}");
    }
}

#[test]
fn many_stars_take_no_time() {
    assert!(!glob_matches(&"*a".repeat(30), &"a".repeat(200).replace("aa", "ab")));
}

#[test]
fn a_glob_with_a_slash_starts_where_the_base_does() {
    assert!(allowed("src", "a.rs", &["src/**"]));
    assert!(allowed("src", "a.rs", &["/src/*.rs"]) && allowed("src", "a.rs", &["./src/*.rs"]));
    assert!(!allowed("src", "sub/a.rs", &["sub/*.rs"]));
    assert!(allowed("", "a.rs", &["/*.rs"]) && !allowed("", "sub/a.rs", &["/*.rs"]));
}

#[test]
fn excluding_a_folder_excludes_what_is_in_it() {
    for glob in ["!vendor", "!vendor/", "!/vendor", "!**/vendor"] {
        assert!(!allowed("", "vendor/x/a.rs", &[glob]), "{glob}");
        assert!(!allowed("", "vendor/x/a.rs", &[glob, "*.rs"]), "{glob}");
        assert!(allowed("", "src/a.rs", &[glob]), "{glob}");
    }
    assert!(allowed("", "vendor", &["!vendor/"]), "a slash at the end is for folders only");
    assert!(allowed("vendor", "a.rs", &["!vendor"]), "the folder that was named is searched all the same");
}

#[test]
fn the_last_glob_that_matches_decides() {
    assert!(allowed("", "a.rs", &["!*.rs", "a.rs"]));
    assert!(!allowed("", "a.rs", &["a.rs", "!*.rs"]));
}

#[test]
fn a_dot_slash_starts_a_glob_at_the_base_as_a_slash_does() {
    for glob in ["!./gen", "!/gen", "!./gen/"] {
        assert!(!allowed("", "gen/a", &[glob]) && allowed("", "src/gen/a", &[glob]), "{glob}");
    }
}

#[test]
fn two_stars_within_a_name_exclude_no_more_than_in_rg() {
    assert!(allowed("", "src/sub/a.ts", &["!src/**.ts"]) && !allowed("", "src/a.ts", &["!src/**.ts"]));
    assert!(allowed("", "src/sub/a.ts", &["src/**.ts"]), "one that includes looks further, so nothing is missed");
    assert!(!allowed("", "src/sub/a.ts", &["!src/**"]) && !allowed("", "src/sub/a.ts", &["!{lib,src/**}"]));
}

#[test]
fn a_folder_may_hold_a_match_unless_its_globs_start_elsewhere() {
    let may = |folder: &str, raw: &[&str]| globs(raw).may_fit_in("", folder);
    assert!(may("gen", &[]) && may("gen", &["*.ts"]) && may("gen", &["**/x/*.ts"]) && may("gen", &["!src"]));
    assert!(may("gen", &["gen/sub/*.ts"]) && may("gen/sub", &["gen/**"]) && may("gen", &["{gen,src}/*.ts"]));
    assert!(!may("gen", &["src/**"]) && !may("gen", &["!gen"]) && !may("gen", &["!gen", "*.ts"]) && !may("gen", &["general/**"]));
    assert!(globs(&["gen/**"]).ask_for("", "gen") && globs(&["a/gen/x.ts"]).ask_for("a", "gen"));
    assert!(!globs(&["*.ts"]).ask_for("", "gen") && !globs(&["!gen/**"]).ask_for("", "gen") && !globs(&["general/**"]).ask_for("", "gen"));
}
