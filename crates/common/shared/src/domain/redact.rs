//! Secret redaction for anything Kael writes outside the session: exports, the audit log
//! and shared transcripts. Pure text in, text out, so every rule is a unit test.
//!
//! Three kinds of secret are recognised, none of them by guessing at entropy:
//! well-known token shapes (`sk-...`, `ghp_...`, `AKIA...`, JWTs), the value of a setting
//! whose name says it is secret (`API_KEY=...`, `"password": "..."`), and `Bearer` tokens.
//! PEM private-key blocks are dropped whole.

/// What a secret is replaced by.
pub const MASK: &str = "[REDACTED]";

/// `text` with every secret masked. Idempotent: redacting redacted text changes nothing.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for finding in crate::domain::secrets::scan(text) {
        out.push_str(&text[at..finding.range.start]);
        out.push_str(MASK);
        if finding.kind == crate::domain::secrets::SecretKind::PrivateKey {
            out.push_str(" (private key)");
        }
        at = finding.range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// `text`, which may end in the middle, with a private key masked that it doesn't end. [`redact`]
/// takes everything after such a key for a part of it, and what is put after this text would be
/// masked too. What the text itself goes on with, as one that only names the key's first line
/// does, stays.
pub fn without_half_key(text: &str) -> String {
    let half = |f: &crate::domain::secrets::Finding| {
        let key = &text[f.range.clone()];
        f.kind == crate::domain::secrets::SecretKind::PrivateKey && !(key.contains("-----END ") && key.ends_with("-----"))
    };
    let Some(key) = crate::domain::secrets::scan(text).into_iter().find(half) else { return text.to_string() };
    let after = after_key(&text[key.range.clone()]);
    format!("{}{MASK} (private key){}", &text[..key.range.start], without_half_key(after))
}

/// What follows in `text` on the key that it starts with and doesn't end: from the first line of
/// prose after the last line that can only be a part of the key.
fn after_key(text: &str) -> &str {
    let kinds: [fn(char) -> bool; 3] = [char::is_lowercase, char::is_uppercase, char::is_numeric];
    let holds = |line: &str, least: usize| base64_runs(line).any(|run| run.len() >= least && kinds.iter().all(|kind| run.contains(*kind)));
    let end_of_one = |line: &str| line.trim_start().starts_with("-----") || holds(line, 16);
    let first = text.match_indices("-----").nth(1).map_or(text.len(), |(at, dashes)| at + dashes.len());
    let mut lines = Vec::new();
    let mut at = first;
    for line in text[first..].split_inclusive('\n') {
        lines.push((at, line));
        at += line.len();
    }
    let last_row = lines.iter().rposition(|(_, line)| holds(line, 40)).unwrap_or(0);
    let prose = lines[last_row..].iter().find(|(_, line)| line.split_whitespace().count() > 2 && !end_of_one(line));
    prose.map_or("", |(at, _)| &text[if *at > first { at - 1 } else { first }..])
}

fn base64_runs(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_written_key_hides_nothing_that_comes_after_it() {
        let begin = format!("-----BEGIN RSA {} KEY-----", "PRIVATE");
        let end = format!("-----END RSA {} KEY-----", "PRIVATE");
        for half in [begin.clone(), format!("{begin}\nabc"), format!("{begin}\nabc\n-----"), format!("{begin}\nabc\n{}", &end[..20])] {
            let kept = without_half_key(&format!("Here:\n{half}"));
            assert_eq!(kept, format!("Here:\n{MASK} (private key)"));
            assert!(redact(&format!("{kept}\nand my next message")).ends_with("\nand my next message"));
        }
        let row = "Kq7x".repeat(16);
        for (written, kept) in [
            (format!("Look for `{begin}` in the logs.\nThen go on."), format!("Look for `{MASK} (private key)` in the logs.\nThen go on.")),
            (format!("{begin}\nDEK-Info: AES,AB\n\n{row}\nKq7=\nIt was cut off here."), format!("{MASK} (private key)\nIt was cut off here.")),
            (format!("{begin} is the top line\n  1 | {row}\nand so on, see"), format!("{MASK} (private key)\nand so on, see")),
            (format!("{begin} is how one starts, and\n{begin}\n{row}"), format!("{MASK} (private key)")),
            (format!("{begin}\n1 | {row}\n2 | {}", &row[..30]), format!("{MASK} (private key)")),
            (
                format!("Look for `{begin}` in the logs.\nIt is crates/common/session/src/infrastructure/session_file, at {}.\nThen go on.", "0a1b".repeat(10)),
                format!("Look for `{MASK} (private key)` in the logs.\nIt is crates/common/session/src/infrastructure/session_file, at {}.\nThen go on.", "0a1b".repeat(10)),
            ),
            (format!("Not {begin} and not that other {begin} but this one here"), format!("Not {MASK} (private key) and not that other {MASK} (private key) but this one here")),
            (format!("Not {begin} but the path crates/common/shared/src/domain/x"), format!("Not {MASK} (private key) but the path crates/common/shared/src/domain/x")),
            (format!("{begin}\\n{row}\\n{row}"), format!("{MASK} (private key)")),
        ] {
            assert_eq!(without_half_key(&written), kept);
        }
        for whole in ["", "Half a sen", &format!("{begin}\nabc\n{end}"), &format!("{begin}\nabc\n{end}\nThen")] {
            assert_eq!(without_half_key(whole), whole);
        }
    }

    #[test]
    fn known_token_shapes_are_masked() {
        for secret in [
            "sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "AKIAABCDEFGHIJKLMNOP",
            "xoxb-1234567890-abcdefghij",
            concat!("eyJhbGciOiJIUzI1NiJ9.", "eyJzdWIiOiIxMjM0NTY3ODkwIn0.", "dBjftJeZ4CVPmB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        ] {
            assert_eq!(redact(&format!("use {secret} now")), format!("use {MASK} now"), "{secret}");
        }
    }

    #[test]
    fn shared_detection_covers_additional_tokens_and_spaced_assignments() {
        for secret in [
            "ASIAABCDEFGHIJKLMNOP",
            "ghr_abcdefghijklmnopqrstuvwxyz0123456789",
            "xoxa-1234567890-abcdefghij",
            "xoxr-1234567890-abcdefghij",
            "xoxs-1234567890-abcdefghij",
        ] {
            assert_eq!(redact(&format!("use {secret} now")), format!("use {MASK} now"), "{secret}");
        }
        assert_eq!(redact("SECRET = hunter2hunter2"), format!("SECRET = {MASK}"));
    }

    #[test]
    fn ordinary_words_and_short_values_stay() {
        for plain in ["the sk-learn package", "task-runner", "token=1", "max_tokens: 4096", "max_tokens: 100000", "token_count=123456", "tokens_used: 1500000","key=a", "see AKIA docs"] {
            assert_eq!(redact(plain), plain, "{plain}");
        }
    }

    #[test]
    fn a_numeric_token_credential_is_still_masked() {
        assert_eq!(redact("token=123456"), format!("token={MASK}"));
        assert_eq!(redact("access_tokens: abcdef123456"), format!("access_tokens: {MASK}"));
    }

    #[test]
    fn a_value_after_a_secret_name_is_masked_in_each_spelling() {
        assert_eq!(redact("ANTHROPIC_API_KEY=hunter2hunter2"), format!("ANTHROPIC_API_KEY={MASK}"));
        assert_eq!(redact("export DB_PASSWORD='p4ssw0rd!'"), format!("export DB_PASSWORD='{MASK}'"));
        assert_eq!(redact(r#"{"client_secret": "abc123def456", "ok": 1}"#), format!(r#"{{"client_secret": "{MASK}", "ok": 1}}"#));
        assert_eq!(redact(concat!("pass", "word: swordfish")), format!(concat!("pass", "word: {}"), MASK));
    }

    #[test]
    fn bearer_tokens_are_masked() {
        assert_eq!(redact("Authorization: Bearer abcdef123456.xyz"), format!("Authorization: Bearer {MASK}"));
        assert_eq!(redact("curl -H 'authorization: bearer abcdef123456'"), format!("curl -H 'authorization: bearer {MASK}'"));
    }

    #[test]
    fn a_private_key_block_is_dropped_whole() {
        let text = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIEow\nxyz\n-----END RSA PRIVATE KEY-----\nafter\n";
        assert_eq!(redact(text), format!("before\n{MASK} (private key)\nafter\n"));
    }

    #[test]
    fn redacting_twice_changes_nothing_and_multibyte_text_survives() {
        let text = "tok=sk-ant-api03-abcdefghijklmnopqrstuvwxyz and SECRET=abcdefgh, café ✓";
        let once = redact(text);
        assert_eq!(redact(&once), once);
        assert!(once.ends_with("café ✓"), "{once}");
        assert!(!once.contains("abcdefgh"));
    }
}
