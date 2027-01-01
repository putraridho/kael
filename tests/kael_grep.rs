//! The real `kael-grep`, run from a folder of its own: where its globs start, what it prints to
//! stderr and how it exits.

use std::path::Path;
use std::process::Command;

use kael_testkit::scratch_dir::scratch_dir;

/// What `kael-grep` came to in `dir`: its exit code, stdout and stderr.
fn grep(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_kael-grep")).args(args).current_dir(dir).output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace('\\', "/").replace("\r\n", "\n");
    (out.status.code().unwrap(), text(&out.stdout), text(&out.stderr))
}

fn project(name: &str) -> std::path::PathBuf {
    let dir = scratch_dir("kael-grep", name);
    for (file, text) in [("src/a.ts", "foo\n"), ("src/sub/b.tsx", "bar\n"), ("lib/c.ts", "foo\n")] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn a_glob_with_a_slash_starts_at_the_current_folder() {
    let dir = project("globs");
    let found = (0, "src/a.ts:1:foo\n".to_string(), String::new());
    for args in [&["-g", "src/**", "foo", "src"][..], &["-g", "src/**", "foo"], &["-g", "src/*.{ts,tsx}", "foo", "./src/"], &["foo", "src", "-g", "*.[t]s"]] {
        assert_eq!(grep(&dir, args), found, "{args:?}");
    }
    let whole = dir.join("src");
    let (code, out, _) = grep(&dir, &["-l", "-g", "src/**", "foo", &whole.to_string_lossy()]);
    assert_eq!((code, out.lines().count()), (0, 1), "{out}");
    for root in ["../src", "./../src"] {
        let (code, out, _) = grep(&dir.join("lib"), &["-l", "-g", "sub/**", "bar", root]);
        assert_eq!((code, out.as_str()), (0, "../src/sub/b.tsx\n"), "outside the current folder a glob starts at the searched one");
    }
    assert_eq!(grep(&dir, &["-l", "foo", "./src/a.ts", "src"]).1, "src/a.ts\n", "one file, however it was named");
}

#[test]
fn several_patterns_and_a_path_before_them_all_count() {
    let dir = project("patterns");
    assert_eq!(grep(&dir, &["src", "-e", "foo", "-e", "bar"]), (0, "src/a.ts:1:foo\nsrc/sub/b.tsx:1:bar\n".into(), String::new()));
}

#[test]
fn no_matches_is_said_only_after_a_full_search() {
    let dir = project("codes");
    let (code, out, err) = grep(&dir, &["absent"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("kael-grep: no match; "), "{err}");
    assert_eq!(grep(&dir, &["-q", "absent"]), (1, String::new(), String::new()));
    let (code, out, err) = grep(&dir, &["foo", "scr"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.starts_with("kael-grep: scr: "), "{err}");
    let (code, out, err) = grep(&dir, &["foo", "scr", "src"]);
    assert_eq!((code, out.as_str()), (2, "src/a.ts:1:foo\n"));
    assert!(err.contains("scr"), "{err}");
    let (code, _, err) = grep(&dir, &["foo", "-g", "*.rs"]);
    assert!(code == 2 && err.contains("no files were searched"), "{err}");
    let (code, _, err) = grep(&dir, &["foo", "-g", "*.{ts"]);
    assert!(code == 2 && err.contains("invalid glob"), "{err}");
}
