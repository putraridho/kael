//! The last provider probe, kept on disk so the next start does not wait for the provider
//! CLIs (a probe runs five of them and takes up to 5 s; a cache read takes well under a
//! millisecond). A cached answer is only used while it is fresh ([`TTL_MS`]), was made with
//! the same `PATH` and provider settings ([`fingerprint`]), and says something definite for
//! every provider. The session then probes again in the background and corrects the screen
//! if anything changed, so a stale answer lives for a moment, never for a session.
//!
//! What this process heard last is also kept in memory ([`heard`]), where a provider that could
//! not be told is kept too: a program that opens several sessions (Turnout) asks the CLIs for
//! the first one only, even on a machine where one of them never answers in time.
//!
//! It stores state, plan, models and the probe's own short words; no keys, no account names.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::availability::{Availability, State};
use kael_backend::ProviderId;
use kael_shared::ALL_PROVIDERS;

/// How long a probe answer may be reused.
pub const TTL_MS: u64 = 10 * 60 * 1000;

const FILE_NAME: &str = "probe-cache.json";

/// The settings a probe's answer depends on. A different value means a different machine
/// as far as the probe is concerned, so the cache is not used.
const FINGERPRINT_VARS: [&str; 7] = ["PATH", "HOME", "CLAUDE_BIN", "CODEX_BIN", "GROK_BIN", "GEMINI_BIN", "AGY_BIN"];

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StateWire {
    Ready,
    NotInstalled,
    NotLoggedIn,
    NoKey,
    NoPlan,
    Unknown,
}

impl From<State> for StateWire {
    fn from(value: State) -> Self {
        match value {
            State::Ready => Self::Ready,
            State::NotInstalled => Self::NotInstalled,
            State::NotLoggedIn => Self::NotLoggedIn,
            State::NoKey => Self::NoKey,
            State::NoPlan => Self::NoPlan,
            State::Unknown => Self::Unknown,
        }
    }
}

impl From<StateWire> for State {
    fn from(value: StateWire) -> Self {
        match value {
            StateWire::Ready => Self::Ready,
            StateWire::NotInstalled => Self::NotInstalled,
            StateWire::NotLoggedIn => Self::NotLoggedIn,
            StateWire::NoKey => Self::NoKey,
            StateWire::NoPlan => Self::NoPlan,
            StateWire::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    provider: String,
    state: StateWire,
    plan: Option<String>,
    models: Option<Vec<String>>,
    detail: String,
    verified: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile {
    saved_ms: u64,
    fingerprint: u64,
    entries: Vec<Entry>,
}

/// Where the cache lives, when there is a state directory.
pub fn default_path() -> Option<PathBuf> {
    kael_shared::infrastructure::jsonl_log::state_dir().map(|d| d.join(FILE_NAME))
}

/// Whether the user turned the cache off with `JEV_PROBE_CACHE=off`.
pub fn disabled(setting: Option<&str>) -> bool {
    matches!(setting.map(|s| s.trim().to_ascii_lowercase()).as_deref(), Some("off" | "0" | "false" | "no"))
}

fn agy_oauth_token_stamp(home: Option<&str>) -> Option<(u64, u64, u32)> {
    let home = home?;
    let meta = std::fs::metadata(Path::new(home).join(".gemini/antigravity-cli/antigravity-oauth-token")).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    Some((meta.len(), modified.0, modified.1))
}

/// A number that changes when what a probe would find changes. `lookup` reads one setting.
/// Whether a DeepSeek key exists matters (it decides that provider), its value does not and is
/// never hashed; of an OpenCode key its mark is, since OpenCode was asked about that key. Includes the
/// `agy` OAuth token file's existence, size, and mtime so logging out invalidates cached
/// `Gemini: Ready` entries.
pub fn fingerprint(lookup: &dyn Fn(&str) -> Option<String>) -> u64 {
    let mut h = DefaultHasher::new();
    "provider-readiness-v6".hash(&mut h);
    for name in FINGERPRINT_VARS {
        name.hash(&mut h);
        lookup(name).hash(&mut h);
    }
    agy_oauth_token_stamp(lookup("HOME").as_deref()).hash(&mut h);
    lookup("DEEPSEEK_API_KEY").is_some_and(|k| !k.trim().is_empty()).hash(&mut h);
    super::opencode_go::mark_of_key(lookup).hash(&mut h);
    lookup("XAI_API_KEY").is_some_and(|k| !k.trim().is_empty()).hash(&mut h);
    for host in kael_catalog::domain::uncensored::HOSTS {
        kael_catalog::domain::uncensored::key_of(*host, lookup).is_some().hash(&mut h);
    }
    h.finish()
}

/// The cached answers, when they may be used right now.
pub fn load(path: &Path, now_ms: u64, fingerprint: u64) -> Option<Vec<Availability>> {
    let file: CacheFile = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let fresh = now_ms.saturating_sub(file.saved_ms) < TTL_MS && file.saved_ms <= now_ms.saturating_add(60_000);
    if !fresh || file.fingerprint != fingerprint {
        return None;
    }
    let avail: Vec<Availability> = file
        .entries
        .into_iter()
        .filter_map(|e| {
            Some(Availability { provider: e.provider.parse::<ProviderId>().ok()?, state: e.state.into(), plan: e.plan, models: e.models, detail: e.detail, verified: e.verified })
        })
        .collect();
    let complete = ALL_PROVIDERS.iter().all(|p| avail.iter().any(|a| a.provider == *p));
    (complete && avail.iter().all(|a| a.state != State::Unknown)).then_some(avail)
}

fn gemini_agy_unlisted(avail: &[Availability], agy_installed: bool) -> bool {
    agy_installed
        && avail
            .iter()
            .any(|a| a.provider == ProviderId::Gemini && a.state == State::Ready && a.models.is_none() && a.detail == "agy login")
}

/// Remember `avail` for the next start. Nothing is written when any provider could not be
/// told (an Unknown answer is not worth reusing), or when `agy` is installed and Gemini is
/// Ready without an advertised model list (so a transient 4s `agy acp` timeout is never
/// cached). Written to a temporary file and renamed, so a reader never sees half a file.
/// Best effort: a failure only costs the speed-up.
pub fn save(path: &Path, now_ms: u64, fingerprint: u64, avail: &[Availability]) {
    let agy_bin = kael_backend::infrastructure::gemini::gemini_cli::GeminiBackend::antigravity().bin;
    let agy_installed = super::probe_host::installed_for_real(&agy_bin);
    save_for(path, now_ms, fingerprint, avail, agy_installed);
}

fn save_for(path: &Path, now_ms: u64, fingerprint: u64, avail: &[Availability], agy_installed: bool) {
    if avail.iter().any(|a| a.state == State::Unknown) || gemini_agy_unlisted(avail, agy_installed) {
        return;
    }
    let entries = avail
        .iter()
        .map(|a| Entry { provider: a.provider.as_str().to_string(), state: a.state.into(), plan: a.plan.clone(), models: a.models.clone(), detail: a.detail.clone(), verified: a.verified })
        .collect();
    let Ok(text) = serde_json::to_string(&CacheFile { saved_ms: now_ms, fingerprint, entries }) else { return };
    let _ = kael_shared::infrastructure::private_file::write_atomic(path, &text);
}

/// What this process heard last, when, and under which settings.
struct Heard {
    at_ms: u64,
    fingerprint: u64,
    avail: Vec<Availability>,
}

static HEARD: std::sync::Mutex<Option<Heard>> = std::sync::Mutex::new(None);

/// How recent an answer heard by this process must be for the CLIs not to be asked again
/// behind it: sessions opened one after the other share one round of asking.
const JUST_NOW_MS: u64 = 15_000;

fn heard_store() -> std::sync::MutexGuard<'static, Option<Heard>> {
    HEARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Remember `avail` for the rest of this process, whatever it says.
pub fn note_heard(now_ms: u64, fingerprint: u64, avail: &[Availability]) {
    *heard_store() = Some(Heard { at_ms: now_ms, fingerprint, avail: avail.to_vec() });
}

/// Put a provider's later `answer` in the place of the one heard first.
pub fn note_late(answer: &Availability) {
    if let Some(slot) = heard_store().as_mut().and_then(|h| h.avail.iter_mut().find(|a| a.provider == answer.provider)) {
        *slot = answer.clone();
    }
}

/// What this process heard under the same settings while it is fresh.
pub fn heard(now_ms: u64, fingerprint: u64) -> Option<Vec<Availability>> {
    let store = heard_store();
    let last = store.as_ref()?;
    (last.fingerprint == fingerprint && now_ms.saturating_sub(last.at_ms) < TTL_MS).then(|| last.avail.clone())
}

/// Whether this process heard from the CLIs moments ago.
pub fn heard_just_now(now_ms: u64) -> bool {
    heard_store().as_ref().is_some_and(|h| now_ms.saturating_sub(h.at_ms) < JUST_NOW_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(state: State) -> Vec<Availability> {
        ALL_PROVIDERS
            .iter()
            .map(|p| Availability { provider: *p, state, plan: Some("max".into()), models: Some(vec!["m".into()]), detail: "ok".into(), verified: true })
            .collect()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-probecache-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir.join(FILE_NAME)
    }

    #[test]
    fn a_saved_probe_is_read_back_while_fresh() {
        let path = temp("roundtrip");
        save(&path, 1_000, 7, &all(State::Ready));
        assert_eq!(serde_json::to_string(&StateWire::from(State::NotInstalled)).unwrap(), "\"not_installed\"");
        assert_eq!(serde_json::to_string(&StateWire::from(State::NotLoggedIn)).unwrap(), "\"not_logged_in\"");
        assert_eq!(serde_json::to_string(&StateWire::from(State::NoKey)).unwrap(), "\"no_key\"");
        assert_eq!(load(&path, 1_000 + TTL_MS - 1, 7), Some(all(State::Ready)));
    }

    #[test]
    fn an_old_cache_or_one_from_another_setup_is_not_used() {
        let path = temp("stale");
        save(&path, 1_000, 7, &all(State::Ready));
        assert_eq!(load(&path, 1_000 + TTL_MS, 7), None, "too old");
        assert_eq!(load(&path, 2_000, 8), None, "different PATH or settings");
        assert_eq!(load(&path, 0, 7), Some(all(State::Ready)), "a small clock step back is tolerated");
        let future = temp("future");
        save(&future, 10_000_000, 7, &all(State::Ready));
        assert_eq!(load(&future, 1_000, 7), None, "a clock far in the past must not make it eternal");
    }

    #[test]
    fn unknown_answers_are_never_cached() {
        let path = temp("unknown");
        let mut avail = all(State::Ready);
        avail[2].state = State::Unknown;
        save(&path, 1_000, 7, &avail);
        assert_eq!(load(&path, 1_001, 7), None);
    }

    #[test]
    fn a_missing_provider_or_a_broken_file_is_a_miss_not_a_crash() {
        let path = temp("broken");
        assert_eq!(load(&path, 1, 7), None);
        assert!(std::fs::write(&path, "{not json").is_ok());
        assert_eq!(load(&path, 1, 7), None);
        save(&path, 1_000, 7, &all(State::Ready)[..4]);
        assert_eq!(load(&path, 1_001, 7), None, "an incomplete list is not enough to route on");
    }

    #[test]
    fn the_fingerprint_follows_path_and_key_presence_but_never_the_key() {
        let with = |path: &'static str, key: Option<&'static str>| {
            fingerprint(&move |name| match name {
                "PATH" => Some(path.to_string()),
                "DEEPSEEK_API_KEY" => key.map(String::from),
                _ => None,
            })
        };
        assert_eq!(with("/a", Some("k1")), with("/a", Some("k2")));
        assert_ne!(with("/a", None), with("/a", Some("k1")));
        assert_ne!(with("/a", None), with("/b", None));
        let with_go = |key: Option<&'static str>, claude: &'static str| {
            fingerprint(&move |name| match name {
                "OPENCODE_API_KEY" => key.map(String::from),
                "CLAUDE_BIN" => Some(claude.to_string()),
                _ => None,
            })
        };
        assert_ne!(with_go(None, "/x"), with_go(Some("k1"), "/x"));
        assert_ne!(with_go(Some("k1"), "/x"), with_go(Some("k2"), "/x"), "OpenCode was asked about this very key");
        let with_agy = |agy: Option<&'static str>| {
            fingerprint(&move |name| match name {
                "AGY_BIN" => agy.map(String::from),
                _ => None,
            })
        };
        assert_ne!(with_agy(None), with_agy(Some("/usr/local/bin/agy")));
    }

    #[test]
    fn ready_gemini_without_models_is_not_cached_when_agy_is_installed() {
        let mut avail = all(State::Ready);
        let gemini = avail.iter_mut().find(|a| a.provider == ProviderId::Gemini).unwrap();
        gemini.models = None;
        gemini.detail = "agy login".into();

        let skipped = temp("agy-unlisted");
        let _ = std::fs::remove_file(&skipped);
        save_for(&skipped, 1_000, 7, &avail, true);
        assert_eq!(load(&skipped, 1_001, 7), None, "must not cache a 4s agy timeout");

        let gemini_cli = temp("gemini-cli-unlisted");
        save_for(&gemini_cli, 1_000, 7, &avail, false);
        assert_eq!(load(&gemini_cli, 1_001, 7), Some(avail.clone()), "gemini CLI has no model list");

        avail.iter_mut().find(|a| a.provider == ProviderId::Gemini).unwrap().detail = "gemini login".into();
        let gemini_cli_alongside_agy = temp("gemini-cli-alongside-agy");
        save_for(&gemini_cli_alongside_agy, 1_000, 7, &avail, true);
        assert_eq!(
            load(&gemini_cli_alongside_agy, 1_001, 7),
            Some(avail.clone()),
            "logged-out agy with configured gemini CLI must still cache"
        );

        let gemini = avail.iter_mut().find(|a| a.provider == ProviderId::Gemini).unwrap();
        gemini.detail = "agy login".into();
        gemini.state = State::NotLoggedIn;
        let not_logged_in = temp("agy-not-logged-in");
        save_for(&not_logged_in, 1_000, 7, &avail, true);
        assert_eq!(load(&not_logged_in, 1_001, 7), Some(avail));
    }

    #[test]
    fn the_cache_can_be_turned_off() {
        assert!(disabled(Some("off")) && disabled(Some(" OFF ")) && disabled(Some("0")));
        assert!(!disabled(None) && !disabled(Some("on")));
    }

    #[test]
    fn this_process_reuses_what_it_heard_even_when_a_provider_could_not_be_told() {
        let mut avail = all(State::Ready);
        avail[0].state = State::Unknown;
        assert_eq!(heard(1_000, 42), None, "nothing heard under these settings");
        note_heard(1_000, 42, &avail);
        assert_eq!(heard(2_000, 42), Some(avail.clone()));
        avail[0].state = State::Ready;
        note_late(&avail[0]);
        assert_eq!(heard(2_000, 42), Some(avail), "one that answered later is known from then on");
        assert!(heard_just_now(1_000 + JUST_NOW_MS - 1) && !heard_just_now(1_000 + JUST_NOW_MS));
        assert_eq!(heard(2_000, 43), None, "other settings, another machine");
        assert_eq!(heard(1_000 + TTL_MS, 42), None, "too old");
    }

    #[test]
    fn agy_logout_invalidates_fingerprint_and_cached_ready_entry() {
        let home = kael_testkit::scratch_dir::scratch_dir("probecache-logout", "home");
        let agy_dir = home.join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&agy_dir).unwrap();
        let token = agy_dir.join("antigravity-oauth-token");
        std::fs::write(&token, "oauth-token-1").unwrap();

        let home_str = home.to_string_lossy().into_owned();
        let fp = || fingerprint(&|name| (name == "HOME").then(|| home_str.clone()));
        let logged_in_fp = fp();

        let cache_path = home.join(FILE_NAME);
        save_for(&cache_path, 1_000, logged_in_fp, &all(State::Ready), true);
        assert!(load(&cache_path, 1_001, logged_in_fp).is_some());

        std::fs::write(&token, "").unwrap();
        let emptied_fp = fp();
        assert_ne!(logged_in_fp, emptied_fp);
        assert_eq!(load(&cache_path, 1_001, emptied_fp), None);

        std::fs::remove_file(&token).unwrap();
        let removed_fp = fp();
        assert_ne!(logged_in_fp, removed_fp);
        assert_eq!(load(&cache_path, 1_001, removed_fp), None);
    }
}
