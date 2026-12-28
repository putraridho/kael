//! Keyword-based security detection: the hard rule that sends security-sensitive requests to the strong model.

use std::collections::HashSet;
use std::sync::LazyLock;

use super::local_judge::is_security_work;
use super::word_hash::WordHash;

type WordSet = HashSet<&'static str, WordHash>;

/// Strong signals: vulnerability classes, secrets, crypto, auditing. Matched as
/// whole words (lowercased, split on non-alphanumerics) so "author" or "HashMap"
/// don't hit.
const SECURITY_STRONG_WORDS: &[&str] = &[
    "idor", "injection", "xss", "csrf", "ssrf", "rce", "traversal", "pollution",
    "privilege", "privileges", "exploit", "exploits", "unsafe", "arbitrary",
    "secret", "secrets", "password", "passwords", "passwd", "passphrase",
    "credential", "credentials", "apikey", "hmac", "signature", "signatures",
    "bcrypt", "argon2", "scrypt", "pbkdf2", "cipher", "csp", "escape", "escaping",
    "secure", "securely", "security", "allowlist", "allowlists", "denylist", "blocklist",
    "isolation", "tenant", "tenants", "leak", "leaks", "leakage", "leaking", "redos", "untrusted",
    "bypass", "forge", "forged", "forgery", "noopener", "tabnabbing", "dangerously",
];
const SECURITY_STRONG_PREFIXES: &[&str] = &[
    "vulnerab", "sanitiz", "sanitis", "escalat", "audit", "crypt", "encrypt", "decrypt",
    "inject", "poison", "exfiltrat",
];
const SECURITY_STRONG_PHRASES: &[&str] =
    &["api key", "access key", "private key", "mass assignment", "path travers", "javascript:"];

/// Weak signals: auth plumbing. Routine to read about, risky to change.
const SECURITY_WEAK_WORDS: &[&str] = &[
    "auth", "authn", "authz", "oauth", "oauth2", "oidc", "saml", "sso", "jwt", "jwts",
    "login", "logout", "signin", "signup", "session", "sessions", "cookie", "cookies",
    "token", "tokens", "cors", "permission", "permissions", "rbac", "tls", "ssl",
    "certificate", "certificates", "webhook", "webhooks", "admin", "parameterize",
    "parameterized", "redirect", "redirects", "origin", "origins", "postmessage", "turnstile",
    "captcha",
];
const SECURITY_WEAK_PREFIXES: &[&str] = &["authenticat", "authoriz", "sandbox"];
/// Common non-security uses of weak words, removed before matching.
const SECURITY_WEAK_EXCLUDES: &[&str] = &["design token", "color token", "css token", "theme token"];

/// `text` with a space before each capital that follows a lowercase letter or digit
/// ("securityLevel" → "security Level", so identifiers match like words), or `None` when no
/// such place exists (the split text then equals `text`). The caller also keeps the original.
fn camel_split(text: &str) -> Option<String> {
    let mut split = String::new();
    let mut prev_lower = false;
    let mut last = 0;
    for (i, c) in text.char_indices() {
        if c.is_uppercase() && prev_lower {
            if split.is_empty() {
                split.reserve(text.len() + 8);
            }
            split.push_str(&text[last..i]);
            split.push(' ');
            last = i;
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
    }
    if last == 0 && split.is_empty() {
        return None;
    }
    split.push_str(&text[last..]);
    Some(split)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

fn word_set(list: &'static [&'static str]) -> WordSet {
    list.iter().copied().collect()
}

static STRONG_WORDS: LazyLock<WordSet> = LazyLock::new(|| word_set(SECURITY_STRONG_WORDS));
static WEAK_WORDS: LazyLock<WordSet> = LazyLock::new(|| word_set(SECURITY_WEAK_WORDS));

fn hit(w: &str, set: &WordSet, prefixes: &[&str]) -> bool {
    set.contains(w) || prefixes.iter().any(|p| w.starts_with(p))
}

/// Longest phrase or exclusion, in bytes: the most a match can reach across the seam.
const LONGEST_SEAM: usize = 16;

/// The text around the seam between a request and its copy ("{lower} {lower_split}"): the last
/// and first bytes of the two halves, joined as they are there.
fn seam(first: &str, second: &str) -> String {
    let mut tail = first.len().saturating_sub(LONGEST_SEAM);
    while !first.is_char_boundary(tail) {
        tail += 1;
    }
    let mut head = LONGEST_SEAM.min(second.len());
    while !second.is_char_boundary(head) {
        head -= 1;
    }
    format!("{} {}", &first[tail..], &second[..head])
}

/// How security-sensitive a request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Security {
    None,
    /// Touches auth/session/token plumbing: fine to explain, risky to change.
    Weak,
    /// Vulnerabilities, secrets, crypto, audits: always the strong model.
    Strong,
}

pub fn security_level(request: &str) -> Security {
    let lower = request.to_lowercase();
    let split = camel_split(request).map(|s| s.to_lowercase());
    let second = split.as_deref().unwrap_or(&lower);
    let joined = seam(&lower, second);
    let has = |list: &[&str]| list.iter().any(|p| lower.contains(p) || joined.contains(p) || (split.is_some() && second.contains(p)));
    if has(SECURITY_STRONG_PHRASES) {
        return Security::Strong;
    }
    if words(&lower).chain(split.iter().flat_map(|s| words(s))).any(|w| hit(w, &STRONG_WORDS, SECURITY_STRONG_PREFIXES)) {
        return Security::Strong;
    }
    if has(SECURITY_WEAK_EXCLUDES) {
        return weak_excluding(&format!("{lower} {second}"));
    }
    if words(&lower).chain(split.iter().flat_map(|s| words(s))).any(|w| hit(w, &WEAK_WORDS, SECURITY_WEAK_PREFIXES)) {
        return Security::Weak;
    }
    Security::None
}

/// The word or phrase that [`security_level`] goes by in `request`, in lowercase.
pub fn security_word(request: &str) -> Option<String> {
    let level = security_level(request);
    let lower = request.to_lowercase();
    let mut text = format!("{lower} {}", camel_split(request).map_or(lower.clone(), |s| s.to_lowercase()));
    let (set, prefixes) = match level {
        Security::None => return None,
        Security::Strong => (&STRONG_WORDS, SECURITY_STRONG_PREFIXES),
        Security::Weak => (&WEAK_WORDS, SECURITY_WEAK_PREFIXES),
    };
    if level == Security::Weak {
        for ex in SECURITY_WEAK_EXCLUDES {
            text = text.replace(ex, " ");
        }
    }
    let word = words(&text).find(|w| hit(w, set, prefixes)).map(str::to_string);
    word.or_else(|| SECURITY_STRONG_PHRASES.iter().find(|p| text.contains(*p)).map(|p| p.to_string()))
}

/// What made Kael take `text`, which the person knows as `place` ("your message"), for security
/// work: the word, or that it was judged so. A weak word alone does not make a judged message
/// security work, so there `judged` says that the word may have had no part in it.
pub fn security_reason(text: &str, place: &str, judged: bool) -> String {
    match security_word(text).filter(|_| !judged || is_security_work(text)) {
        Some(word) => format!("\"{word}\" in {place} reads as security work"),
        None => format!("{place} was judged to be security work"),
    }
}

/// The weak signal of `lower` once the common non-security uses are blanked out.
fn weak_excluding(lower: &str) -> Security {
    let mut weak_text = lower.to_string();
    for ex in SECURITY_WEAK_EXCLUDES {
        weak_text = weak_text.replace(ex, " ");
    }
    if words(&weak_text).any(|w| hit(w, &WEAK_WORDS, SECURITY_WEAK_PREFIXES)) {
        Security::Weak
    } else {
        Security::None
    }
}

/// Chat mode's hard rule: any security signal goes to the strong model, because
/// a confident-looking wrong answer is costly here and Jev's difficulty judgment
/// alone doesn't reliably catch it. It also decides what someone may type to OpenCode Go while it
/// works, in the chat and as a worker: nobody judges such a message, so every signal counts.
pub fn is_security_sensitive(request: &str) -> bool {
    security_level(request) != Security::None
}

/// Why `text` may not be passed on to someone at work on `provider`; nothing keeps it from the others.
pub fn kept_from_worker(provider: kael_shared::ProviderId, text: &str) -> Option<String> {
    let kept = provider == kael_shared::ProviderId::OpenCodeGo && is_security_sensitive(text);
    kept.then(|| format!("{}, which opencode-go never gets", security_reason(text, "it", false)))
}

/// A short, context-dependent follow-up ("go on", "why?", "shorter please").
pub fn is_short_follow_up(request: &str) -> bool {
    request.split_whitespace().nth(8).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split_camel(text: &str) -> String {
        format!("{text} {}", camel_split(text).unwrap_or_else(|| text.to_string()))
    }

    #[test]
    fn security_detection() {
        for r in [
            "hash passwords with bcrypt",
            "write a webhook handler that verifies an HMAC signature",
            "sanitize HTML input",
            "escape SQL strings",
            "generate secure random tokens",
            "store the API key in config",
            "encrypt this field",
            "check routes/projects.ts for path traversal",
            "Check pages.ts for IDOR",
            "Audit cards.ts routes for mass assignment",
            "can a member escalate their own role",
            "call_tool.py lets a workflow call tools by name. Is there an allowlist?",
            "Review storage.py for cross-tenant file leakage",
            "Is there any way to inject a system message through the API?",
            "is the mermaid securityLevel set to strict",
            "do we block javascript: and data: URLs when pasting links",
            "can markdown images exfiltrate data via query strings",
            "never use dangerouslySetInnerHTML here",
        ] {
            assert_eq!(security_level(r), Security::Strong, "{r}");
        }
        for r in [
            "verify a JWT token",
            "set CORS headers",
            "implement session management",
            "where is the login page",
            "where are the Better Auth config and session helpers",
            "Are there CPU and memory limits on sandboxed execution?",
            "How does use_sandbox.py decide which backend to use?",
            "check each window.addEventListener('message') handler validates the origin",
            "validate the redirect path in routes-utils.ts",
        ] {
            assert_eq!(security_level(r), Security::Weak, "{r}");
        }
        for r in [
            "write a Python dataclass for a book with title, author, and year",
            "use a HashMap to count words",
            "rename the variable usr to user",
            "what does HTTP status 404 mean",
            "where are the --ed-* design tokens defined",
            "thanks!",
        ] {
            assert_eq!(security_level(r), Security::None, "{r}");
        }
    }

    /// The original implementation, kept to prove the fast one decides identically.
    fn security_level_reference(request: &str) -> Security {
        let lower = split_camel(request).to_lowercase();
        if SECURITY_STRONG_PHRASES.iter().any(|p| lower.contains(p)) {
            return Security::Strong;
        }
        let words = |text: &str| -> Vec<String> {
            text.split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect()
        };
        let hit = |w: &str, list: &[&str], prefixes: &[&str]| {
            list.contains(&w) || prefixes.iter().any(|p| w.starts_with(p))
        };
        if words(&lower).iter().any(|w| hit(w, SECURITY_STRONG_WORDS, SECURITY_STRONG_PREFIXES)) {
            return Security::Strong;
        }
        let mut weak_text = lower.clone();
        for ex in SECURITY_WEAK_EXCLUDES {
            weak_text = weak_text.replace(ex, " ");
        }
        if words(&weak_text).iter().any(|w| hit(w, SECURITY_WEAK_WORDS, SECURITY_WEAK_PREFIXES)) {
            return Security::Weak;
        }
        Security::None
    }

    #[test]
    fn the_fast_security_level_decides_like_the_reference() {
        let pieces = [
            "hash passwords with bcrypt", "verify a JWT token", "where are the design tokens", "color token and a login", "design",
            "token", "api", "key", "KEY and API", "securityLevel", "postMessage", "the Session cache", "path travers", "javascript:",
            "Σίσυφος ΑΣ", "ÉCOLE Éclair", "design Token", "plain words here", "HashMap", "authenticated user", "SANDBOX", "x",
        ];
        let mut cases: Vec<String> = pieces.iter().map(|p| p.to_string()).collect();
        for (i, a) in pieces.iter().enumerate() {
            for b in &pieces[i..] {
                cases.push(format!("{a} {b}"));
                cases.push(format!("{a}{b}"));
                cases.push(format!("{b}\n{a} and {b}"));
            }
        }
        for case in &cases {
            assert_eq!(security_level(case), security_level_reference(case), "{case:?}");
            let named = security_word(case);
            assert_eq!(named.as_deref().map_or(Security::None, security_level), security_level(case), "{case:?}: {named:?}");
        }
    }

    #[test]
    fn the_word_that_makes_it_security_work_is_named_as_it_was_written() {
        for (text, word) in [
            ("close the modal when I press Escape", "escape"),
            ("look for vulnerabilities in the login code", "vulnerabilities"),
            ("where is the API key read", "api key"),
            ("is securityLevel strict", "security"),
            ("the design tokens and the login page", "login"),
        ] {
            assert_eq!(security_word(text).as_deref(), Some(word), "{text}");
        }
        assert_eq!(security_word("add a retry"), None);
        assert_eq!(security_reason("press escape", "your message", true), "\"escape\" in your message reads as security work");
        assert_eq!(security_reason("what does the session do", "it", true), "it was judged to be security work");
        assert_eq!(security_reason("what does the session do", "it", false), "\"session\" in it reads as security work");
        assert_eq!(security_reason("who may read the board", "your message", true), "your message was judged to be security work");
    }
}
