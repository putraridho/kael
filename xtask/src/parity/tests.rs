//! The masks, the comparison and the diff.

use super::diff::unified_diff;
use super::mask::{compare, mask, Snapshot};

fn snapshot(pairs: &[(&str, &str)]) -> Snapshot {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn mask_dynamic_values() {
    let text = r#"/tmp/example/file 2026-11-20T12:34:56.123Z 1763642096 1763642096123 pid=1234 "process_id":42"#;
    assert_eq!(
        mask(text, &[("/tmp/example".to_string(), "<TMP>")]),
        r#"<TMP>/file <TIMESTAMP> <TIMESTAMP> <TIMESTAMP> pid=<PID> "process_id":<PID>"#
    );
    assert_eq!(mask("1763642096123-1234.json", &[]), "<TIMESTAMP>-<PID>.json");
}

#[test]
fn mask_leaves_other_numbers_and_masks_durations() {
    assert_eq!(mask("12345678901 and 123456789", &[]), "12345678901 and 123456789");
    assert_eq!(mask("model · 1.5s\nWorked for 20ms", &[]), "model · <DURATION>\nWorked for <DURATION>");
    assert_eq!(mask(r#"{"wall_ms":17,"fingerprint":99}"#, &[]), r#"{"wall_ms":<MS>,"fingerprint":<FINGERPRINT>}"#);
    assert_eq!(mask("1763642096-12x", &[]), "<TIMESTAMP>-12x");
}

#[test]
fn comparison_reports_output_exit_and_files() {
    let old = snapshot(&[("stdout", "same\n"), ("exit code", "0"), ("state/log", "before\n")]);
    let new = snapshot(&[("stdout", "same\n"), ("exit code", "1"), ("state/log", "after\n"), ("state/new", "x\n")]);
    let diffs = compare("case", &old, &new);
    assert_eq!(diffs.len(), 3);
    let all = diffs.concat();
    assert!(all.contains("-before"));
    assert!(all.contains("+after"));
    assert!(all.contains("<missing>"));
    assert!(compare("case", &old, &old).is_empty());
    let note = compare("case", &snapshot(&[("stdout", "text")]), &snapshot(&[("stdout", "text\n")]));
    assert!(note[0].contains("No newline"));
}

#[test]
fn unified_diff_matches_difflib() {
    let a = ["a\n", "b\n", "c\n", "d\n", "e\n", "f\n", "g\n", "h\n", "i\n", "j\n"];
    let b = ["a\n", "B\n", "c\n", "d\n", "e\n", "f\n", "g\n", "h\n", "i\n", "j\n", "k\n"];
    let expected = "--- x\n+++ y\n@@ -1,5 +1,5 @@\n a\n-b\n+B\n c\n d\n e\n@@ -8,3 +8,4 @@\n h\n i\n j\n+k\n";
    assert_eq!(unified_diff(&a, &b, "x", "y"), expected);
    assert_eq!(unified_diff(&a, &a, "x", "y"), "");
}

#[test]
fn a_case_runs_in_its_own_masked_environment() {
    use super::sandbox::{make_bin, run_case, Case};
    let scratch = std::env::temp_dir().join(format!("parity-sandbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    let scratch = scratch.canonicalize().unwrap();
    let bin = scratch.join("bin");
    make_bin(&bin).unwrap();
    let script = r#"echo "at $PWD"; echo err >&2; echo data > "$XDG_STATE_HOME/note.txt"; exit 3"#;
    let case = Case {
        binary: &bin.join("sh"),
        args: &["-c", script],
        input: None,
        directory: &scratch.join("0-old"),
        fake_bin: &bin,
        url: "http://127.0.0.1:1",
        source: &scratch,
        scratch: &scratch,
    };
    let (code, snapshot) = run_case(&case).unwrap();
    std::fs::remove_dir_all(&scratch).unwrap();
    assert_eq!(code, 3);
    assert_eq!(snapshot["stdout"], "at <WORK>\n");
    assert_eq!(snapshot["stderr"], "err\n");
    assert_eq!(snapshot["exit code"], "3");
    assert_eq!(snapshot["state/note.txt"], "data\n");
}
