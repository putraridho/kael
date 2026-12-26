//! Pairing codes, session tokens, and strict HTTP/WebSocket header validation for the
//! local party web viewer.

use std::fmt::Write;

use kael_shared::infrastructure::secret::{ct_eq, random_bytes};
use subtle::{Choice, ConditionallySelectable, ConstantTimeEq};
use tokio::sync::watch;

use crate::application::party_feed::Clock;

/// Unambiguous uppercase alphanumeric alphabet (32 characters, exact 5-bit index).
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Fixed-length dummy buffer used when scanning empty session slots in constant time.
const DUMMY_TOKEN: &[u8; 64] = &[0u8; 64];

/// Lifetime of a one-time pairing code in milliseconds.
pub(super) const CODE_TTL_MS: u64 = 60_000;

/// Maximum consecutive wrong guesses before the active pairing code is invalidated.
pub(super) const MAX_CODE_ATTEMPTS: usize = 5;

/// Maximum number of concurrent session tokens; issuing another evicts the oldest.
pub(super) const MAX_SESSIONS: usize = 8;

/// Outcome of exchanging a pairing code for a session token.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ExchangeError {
    Unauthorized,
    Unavailable,
}

struct PairingCode {
    code: String,
    issued_ms: u64,
    attempts: usize,
}

/// Manages one-time pairing codes and bounded session tokens for the local web viewer.
pub(super) struct WebAuth {
    clock: Clock,
    pairing: Option<PairingCode>,
    sessions: [Option<(String, watch::Sender<bool>)>; MAX_SESSIONS],
    next_slot: usize,
}

impl WebAuth {
    pub(super) fn new(clock: Clock) -> Self {
        Self {
            clock,
            pairing: None,
            sessions: std::array::from_fn(|_| None),
            next_slot: 0,
        }
    }

    /// Generates and stores a fresh single-use 8-character pairing code, replacing any
    /// previous unredeemed code.
    pub(super) fn issue_code(&mut self) -> std::io::Result<String> {
        let bytes = random_bytes::<8>()?;
        let mut code = String::with_capacity(8);
        for byte in bytes {
            code.push(CODE_ALPHABET[usize::from(byte & 31)] as char);
        }
        self.pairing = Some(PairingCode {
            code: code.clone(),
            issued_ms: (self.clock)(),
            attempts: 0,
        });
        Ok(code)
    }

    /// Validates `candidate` against the active pairing code using constant-time equality.
    /// On match, consumes the code, stores the new 64-character lowercase hex session token
    /// (evicting and signaling the oldest session when full), and returns the token.
    pub(super) fn exchange(&mut self, candidate: &str) -> Result<String, ExchangeError> {
        let now = (self.clock)();
        let Some(pairing) = self.pairing.as_mut() else {
            return Err(ExchangeError::Unauthorized);
        };
        if now.saturating_sub(pairing.issued_ms) >= CODE_TTL_MS {
            self.pairing = None;
            return Err(ExchangeError::Unauthorized);
        }
        if ct_eq(pairing.code.as_bytes(), candidate.as_bytes()) {
            self.pairing = None;
            let token = mint_session_token().map_err(|_| ExchangeError::Unavailable)?;
            let (evicted_tx, _) = watch::channel(false);
            let slot = self.next_slot % MAX_SESSIONS;
            self.next_slot = self.next_slot.wrapping_add(1);
            if let Some((_, old_tx)) = self.sessions[slot].replace((token.clone(), evicted_tx)) {
                old_tx.send_replace(true);
            }
            return Ok(token);
        }
        pairing.attempts += 1;
        if pairing.attempts >= MAX_CODE_ATTEMPTS {
            self.pairing = None;
        }
        Err(ExchangeError::Unauthorized)
    }

    /// Scans all `MAX_SESSIONS` slots in constant time and returns a receiver that becomes
    /// `true` if the matched session is later evicted.
    pub(super) fn check_token(&self, candidate: &str) -> Option<watch::Receiver<bool>> {
        let candidate_bytes = candidate.as_bytes();
        let mut matched = Choice::from(0u8);
        let mut matched_idx = 0u64;
        for (idx, slot) in self.sessions.iter().enumerate() {
            let (token_bytes, occupied) = match slot {
                Some((token, _)) => (token.as_bytes(), Choice::from(1u8)),
                None => (DUMMY_TOKEN.as_slice(), Choice::from(0u8)),
            };
            let eq = token_bytes.ct_eq(candidate_bytes) & occupied;
            matched |= eq;
            matched_idx = u64::conditional_select(&matched_idx, &(idx as u64), eq);
        }
        if bool::from(matched) {
            self.sessions[matched_idx as usize].as_ref().map(|(_, tx)| tx.subscribe())
        } else {
            None
        }
    }
}

fn mint_session_token() -> std::io::Result<String> {
    let bytes = random_bytes::<32>()?;
    let mut out = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// Accepts only the exact loopback authority `127.0.0.1:<port>`.
pub(super) fn valid_host(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else { return false };
    host == format!("127.0.0.1:{port}")
}

/// Accepts only the exact loopback origin `http://127.0.0.1:<port>`.
pub(super) fn valid_origin(origin: Option<&str>, port: u16) -> bool {
    let Some(origin) = origin else { return false };
    origin == format!("http://127.0.0.1:{port}")
}

/// Accepts absent `Sec-Fetch-Site` or exact lowercase `"same-origin"` or `"none"`.
pub(super) fn valid_fetch_site(site: Option<&str>) -> bool {
    matches!(site, None | Some("same-origin") | Some("none"))
}

/// Extracts `<token>` from `Sec-WebSocket-Protocol` when it consists strictly of a single
/// `"kael"` entry and a single `"kael.<64 lowercase hex>"` entry, with no empty or extra
/// subprotocols.
pub(super) fn extract_ws_token(protocol_header: Option<&str>) -> Option<&str> {
    let header = protocol_header?;
    let mut has_kael = false;
    let mut token: Option<&str> = None;
    for raw in header.split(',') {
        let part = raw.trim();
        if part.is_empty() {
            return None;
        }
        if part == "kael" {
            if has_kael {
                return None;
            }
            has_kael = true;
        } else if let Some(candidate) = part.strip_prefix("kael.") {
            if candidate.len() != 64
                || !candidate.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                || token.is_some()
            {
                return None;
            }
            token = Some(candidate);
        } else {
            return None;
        }
    }
    has_kael.then_some(token).flatten()
}

/// Strictly parses the raw `/ws` query string into `(task, after, epoch)`.
pub(super) fn parse_ws_query(raw: Option<&str>) -> Result<(Option<String>, u64, Option<String>), ()> {
    let Some(raw) = raw else { return Ok((None, 0, None)) };
    if raw.is_empty() {
        return Ok((None, 0, None));
    }
    let mut task: Option<String> = None;
    let mut after: Option<u64> = None;
    let mut epoch: Option<String> = None;
    for segment in raw.split('&') {
        if segment.is_empty() {
            return Err(());
        }
        let (key, value) = segment.split_once('=').ok_or(())?;
        match key {
            "task" => {
                if task.is_some() || value.is_empty() {
                    return Err(());
                }
                let decoded = percent_decode(value)?;
                if decoded.is_empty() || decoded.bytes().any(|b| b < 0x20 || b == 0x7f) {
                    return Err(());
                }
                task = Some(decoded);
            }
            "after" => {
                if after.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(());
                }
                after = Some(value.parse::<u64>().map_err(|_| ())?);
            }
            "epoch" => {
                if epoch.is_some()
                    || value.is_empty()
                    || value.len() > 64
                    || !value.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(());
                }
                epoch = Some(value.to_string());
            }
            _ => return Err(()),
        }
    }
    Ok((task, after.unwrap_or(0), epoch))
}

fn percent_decode(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(());
            }
            let hi = hex_digit(bytes[i + 1]).ok_or(())?;
            let lo = hex_digit(bytes[i + 2]).ok_or(())?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    use super::*;

    fn test_auth(now: Arc<AtomicU64>) -> WebAuth {
        WebAuth::new(Arc::new(move || now.load(Ordering::SeqCst)))
    }

    #[test]
    fn pairing_codes_use_the_unambiguous_alphabet_and_are_single_use() {
        let now = Arc::new(AtomicU64::new(1_000));
        let mut auth = test_auth(now);
        let code = auth.issue_code().expect("code");
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|b| CODE_ALPHABET.contains(&b)), "{code}");

        let token = auth.exchange(&code).expect("first exchange succeeds");
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{token}");
        assert!(auth.check_token(&token).is_some());
        assert!(auth.check_token(&token.to_ascii_uppercase()).is_none());
        assert_eq!(auth.exchange(&code), Err(ExchangeError::Unauthorized));
    }

    #[test]
    fn pairing_code_expires_after_ttl_on_injected_clock() {
        let now = Arc::new(AtomicU64::new(10_000));
        let mut auth = test_auth(now.clone());
        let code = auth.issue_code().expect("code");
        now.store(10_000 + CODE_TTL_MS - 1, Ordering::SeqCst);
        let code2 = auth.issue_code().expect("code2");
        now.store(10_000 + CODE_TTL_MS - 1 + CODE_TTL_MS, Ordering::SeqCst);
        assert_eq!(auth.exchange(&code), Err(ExchangeError::Unauthorized));
        assert_eq!(auth.exchange(&code2), Err(ExchangeError::Unauthorized));

        let code3 = auth.issue_code().expect("code3");
        let issued = now.load(Ordering::SeqCst);
        now.store(issued + CODE_TTL_MS - 1, Ordering::SeqCst);
        assert!(auth.exchange(&code3).is_ok());
    }

    #[test]
    fn five_wrong_guesses_invalidate_the_active_pairing_code() {
        let now = Arc::new(AtomicU64::new(1_000));
        let mut auth = test_auth(now);
        let code = auth.issue_code().expect("code");
        for _ in 0..MAX_CODE_ATTEMPTS {
            assert_eq!(auth.exchange("ZZZZZZZZ"), Err(ExchangeError::Unauthorized));
        }
        assert_eq!(auth.exchange(&code), Err(ExchangeError::Unauthorized));

        let fresh = auth.issue_code().expect("fresh");
        for _ in 0..(MAX_CODE_ATTEMPTS - 1) {
            assert_eq!(auth.exchange("WRONG000"), Err(ExchangeError::Unauthorized));
        }
        assert!(auth.exchange(&fresh).is_ok());
    }

    #[test]
    fn ninth_session_evicts_and_signals_the_oldest_token() {
        let now = Arc::new(AtomicU64::new(1_000));
        let mut auth = test_auth(now);
        let mut tokens = Vec::new();
        let code0 = auth.issue_code().expect("code0");
        let tok0 = auth.exchange(&code0).expect("tok0");
        let evicted0 = auth.check_token(&tok0).expect("evicted rx");
        assert!(!*evicted0.borrow());
        tokens.push(tok0);
        for _ in 1..MAX_SESSIONS {
            let code = auth.issue_code().expect("code");
            tokens.push(auth.exchange(&code).expect("token"));
            assert!(!*evicted0.borrow());
        }
        let code8 = auth.issue_code().expect("code8");
        tokens.push(auth.exchange(&code8).expect("tok8"));
        assert!(*evicted0.borrow(), "eviction signals live receiver");
        assert!(auth.check_token(&tokens[0]).is_none(), "first session evicted");
        for token in &tokens[1..] {
            assert!(auth.check_token(token).is_some(), "newer session stays valid");
        }
    }

    #[test]
    fn header_checks_enforce_exact_loopback_origin_fetch_site_and_subprotocol() {
        assert!(valid_host(Some("127.0.0.1:8123"), 8123));
        assert!(!valid_host(None, 8123));
        assert!(!valid_host(Some("localhost:8123"), 8123));
        assert!(!valid_host(Some("127.0.0.1:9999"), 8123));
        assert!(!valid_host(Some("127.0.0.1:8123.evil"), 8123));

        assert!(valid_origin(Some("http://127.0.0.1:8123"), 8123));
        assert!(!valid_origin(None, 8123));
        assert!(!valid_origin(Some("null"), 8123));
        assert!(!valid_origin(Some("https://127.0.0.1:8123"), 8123));
        assert!(!valid_origin(Some("http://localhost:8123"), 8123));

        assert!(valid_fetch_site(None));
        assert!(valid_fetch_site(Some("same-origin")));
        assert!(valid_fetch_site(Some("none")));
        assert!(!valid_fetch_site(Some(" Same-Origin ")));
        assert!(!valid_fetch_site(Some("NONE")));
        assert!(!valid_fetch_site(Some("same-origin ")));
        assert!(!valid_fetch_site(Some("cross-site")));
        assert!(!valid_fetch_site(Some("same-site")));
        assert!(!valid_fetch_site(Some("")));

        let tok = "a1b2c3d4".repeat(8);
        let tok_upper = tok.to_ascii_uppercase();
        assert_eq!(extract_ws_token(Some(&format!("kael, kael.{tok}"))), Some(tok.as_str()));
        assert_eq!(extract_ws_token(Some(&format!("kael.{tok}, kael"))), Some(tok.as_str()));
        assert_eq!(extract_ws_token(None), None);
        assert_eq!(extract_ws_token(Some("")), None);
        assert_eq!(extract_ws_token(Some("kael")), None);
        assert_eq!(extract_ws_token(Some(&format!("kael.{tok}"))), None);
        assert_eq!(extract_ws_token(Some(&format!("kael, kael.{tok_upper}"))), None);
        assert_eq!(extract_ws_token(Some(&format!("kael, , kael.{tok}"))), None);
        assert_eq!(extract_ws_token(Some(&format!("kael, kael, kael.{tok}"))), None);
        assert_eq!(extract_ws_token(Some(&format!("kael, kael.{tok}, extra"))), None);
        assert_eq!(extract_ws_token(Some("kael, kael.deadbeef")), None);
        assert_eq!(extract_ws_token(Some(&format!("kael, kael.{tok}0"))), None);
        assert_eq!(extract_ws_token(Some("kael, kael.")), None);
        assert_eq!(extract_ws_token(Some("kael, kael.xyz")), None);
        assert_eq!(extract_ws_token(Some(&format!("kael, kael.{tok}, kael.{tok}"))), None);
    }

    #[test]
    fn ws_query_parser_accepts_only_valid_task_after_and_epoch_params() {
        assert_eq!(parse_ws_query(None), Ok((None, 0, None)));
        assert_eq!(parse_ws_query(Some("")), Ok((None, 0, None)));
        assert_eq!(parse_ws_query(Some("task=abc-1")), Ok((Some("abc-1".into()), 0, None)));
        assert_eq!(parse_ws_query(Some("after=42")), Ok((None, 42, None)));
        assert_eq!(parse_ws_query(Some("epoch=deadbeef01")), Ok((None, 0, Some("deadbeef01".into()))));
        assert_eq!(
            parse_ws_query(Some("task=a%20b&after=7&epoch=0123abcd")),
            Ok((Some("a b".into()), 7, Some("0123abcd".into())))
        );
        let max_epoch = "a".repeat(64);
        assert_eq!(
            parse_ws_query(Some(&format!("epoch={max_epoch}"))),
            Ok((None, 0, Some(max_epoch)))
        );

        assert_eq!(parse_ws_query(Some("foo=bar")), Err(()));
        assert_eq!(parse_ws_query(Some("task=")), Err(()));
        assert_eq!(parse_ws_query(Some("task=a&task=b")), Err(()));
        assert_eq!(parse_ws_query(Some("task=%00")), Err(()));
        assert_eq!(parse_ws_query(Some("task=a%0Ab")), Err(()));
        assert_eq!(parse_ws_query(Some("task=a%1Fb")), Err(()));
        assert_eq!(parse_ws_query(Some("task=a%7Fb")), Err(()));
        assert_eq!(parse_ws_query(Some("after=1&after=2")), Err(()));
        assert_eq!(parse_ws_query(Some("after=-1")), Err(()));
        assert_eq!(parse_ws_query(Some("after=+1")), Err(()));
        assert_eq!(parse_ws_query(Some("after=abc")), Err(()));
        assert_eq!(parse_ws_query(Some("epoch=")), Err(()));
        assert_eq!(parse_ws_query(Some("epoch=zzzz")), Err(()));
        assert_eq!(parse_ws_query(Some(&format!("epoch={}", "a".repeat(65)))), Err(()));
        assert_eq!(parse_ws_query(Some("epoch=aa&epoch=bb")), Err(()));
        assert_eq!(parse_ws_query(Some("task=a&")), Err(()));
        assert_eq!(parse_ws_query(Some("task")), Err(()));
        assert_eq!(parse_ws_query(Some("task=%ZZ")), Err(()));
    }
}
