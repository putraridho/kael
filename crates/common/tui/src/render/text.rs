//! Small text helpers shared by the formatters: one-line cleaning, plurals, and the
//! way counts and durations read.

pub use kael_shared::domain::text::one_line;
pub use kael_shared::domain::wording::{human_count, human_duration};

/// A time of day the way a clock on the wall says it: `6:27 PM`, `12:05 AM`.
pub fn clock_12h(hour: u32, minute: u32) -> String {
    let (h, half) = match hour % 24 {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{h}:{minute:02} {half}")
}

/// The local time now, as [`clock_12h`] says it. `None` if the system cannot tell.
pub fn local_clock() -> Option<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let (hour, minute) = local_hour_minute(now)?;
    Some(clock_12h(hour, minute))
}

/// The wall-clock hour and minute for a Unix time, from the C runtime's local time.
#[cfg(unix)]
fn local_hour_minute(unix_seconds: u64) -> Option<(u32, u32)> {
    let t = libc::time_t::try_from(unix_seconds).ok()?;
    // SAFETY: `localtime_r` writes only into the `tm` we own and hand it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&t, &mut tm) };
    if filled.is_null() {
        return None;
    }
    Some((u32::try_from(tm.tm_hour).ok()?, u32::try_from(tm.tm_min).ok()?))
}

/// The same on Windows, through the C runtime's `_localtime64_s`.
#[cfg(windows)]
fn local_hour_minute(unix_seconds: u64) -> Option<(u32, u32)> {
    /// The C runtime's `struct tm`.
    #[repr(C)]
    #[derive(Default)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
    }
    extern "C" {
        fn _localtime64_s(tm: *mut Tm, time: *const i64) -> i32;
    }
    let t = i64::try_from(unix_seconds).ok()?;
    let mut tm = Tm::default();
    // SAFETY: `_localtime64_s` writes only into the `tm` we own and hand it, and reads one `i64`.
    let failed = unsafe { _localtime64_s(&mut tm, &t) };
    if failed != 0 {
        return None;
    }
    Some((u32::try_from(tm.hour).ok()?, u32::try_from(tm.min).ok()?))
}

pub use kael_shared::domain::wording::{count, plural};

/// `0:42`, `12:05`: how long something has run, from milliseconds.
pub fn elapsed_clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

pub(super) fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// `w7-2` → `w2`: the run tag is left out (every worker of one run shares it); any other
/// id is kept whole.
pub fn short_worker_id(id: &str) -> String {
    kael_orchestration::domain::worker::short_name(id)
}

/// What to call each of these workers side by side: its short id, or its whole id where
/// another of them has the same short id (two servers each made a `w1`).
pub fn worker_names<'a>(ids: impl Iterator<Item = &'a str> + Clone) -> Vec<String> {
    let shorts: Vec<String> = ids.clone().map(short_worker_id).collect();
    ids.zip(&shorts).map(|(id, short)| if shorts.iter().filter(|s| *s == short).count() > 1 { id.to_string() } else { short.clone() }).collect()
}

/// What to call the `past` workers under the `open` ones, newest first: the short id, unless an
/// open or a newer worker has it.
pub fn past_names<'a>(open: &[&str], past: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut taken: Vec<String> = open.iter().map(|id| short_worker_id(id)).collect();
    past.map(|id| {
        let short = short_worker_id(id);
        if taken.contains(&short) {
            return id.to_string();
        }
        taken.push(short.clone());
        short
    })
    .collect()
}

/// A count with thousands set apart: `41203` → `41,203`.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// File extensions that make a bare word read as a file name (`importer.rs`, `README.md`),
/// rather than a method call (`NiceModal.show`).
const FILE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "rb", "java", "kt", "kts", "swift", "c", "h", "cc", "cpp", "hpp", "cs", "m", "mm", "php", "lua", "ex", "exs", "erl", "zig",
    "dart", "scala", "clj", "hs", "ml", "vue", "svelte", "css", "scss", "sass", "less", "html", "htm", "xml", "svg", "png", "jpg", "jpeg", "gif", "webp", "pdf", "md", "mdx", "txt", "rst",
    "json", "jsonl", "toml", "yaml", "yml", "ini", "cfg", "conf", "env", "lock", "sh", "bash", "zsh", "fish", "ps1", "sql", "proto", "graphql", "gql", "csv", "tsv", "log", "diff",
    "patch", "gradle", "tf", "nix", "dockerfile", "mk", "cmake", "plist", "ipynb",
];

/// Whether `s` looks like a file path or a file name: one word, and either a path with a
/// slash (`src/lib.rs`, `~/Playground/app`, `target/`) or a name with a known extension
/// (`importer.rs`); a trailing `:12` or `:12:5` line number is allowed. Used to show paths
/// as something to open (italic and underlined).
pub fn looks_like_path(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}' | '<' | '>' | '=' | ',' | '"' | '\'' | '`' | '*' | '$' | '|' | ';')) {
        return false;
    }
    if s.contains("://") || s.starts_with('-') {
        return false;
    }
    let bare = s.trim_end_matches(|c: char| c.is_ascii_digit() || c == ':');
    let bare = if bare.len() < s.len() && s[bare.len()..].starts_with(':') { bare } else { s };
    if bare.contains('/') {
        let parts: Vec<&str> = bare.split('/').collect();
        if bare.starts_with('/') && parts.len() == 2 && !has_file_extension(parts[1]) {
            return false;
        }
        return bare.starts_with(['/', '.', '~']) || bare.ends_with('/') || parts.len() > 2 || parts.last().is_some_and(|l| has_file_extension(l));
    }
    has_file_extension(bare)
}

fn has_file_extension(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    (!stem.is_empty() || name.starts_with('.')) && FILE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
}

/// Whether `s` is a web link (`https://…`).
pub fn looks_like_url(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("https://") || s.starts_with("http://")) && !s.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_go_by_short_ids_unless_two_share_one() {
        let ids = ["wa1_b2_0-1", "wc3_d4_0-1", "wc3_d4_0-2", "odd"];
        assert_eq!(worker_names(ids.iter().copied()), vec!["wa1_b2_0-1", "wc3_d4_0-1", "w2", "odd"]);
        assert_eq!(worker_names(["wa1_b2_0-1", "wa1_b2_0-2"].iter().copied()), vec!["w1", "w2"]);
    }

    #[test]
    fn a_clock_reads_like_a_wall_clock() {
        for (h, m, s) in [(0, 5, "12:05 AM"), (9, 0, "9:00 AM"), (12, 30, "12:30 PM"), (18, 27, "6:27 PM"), (23, 59, "11:59 PM")] {
            assert_eq!(clock_12h(h, m), s);
        }
        assert!(local_clock().is_some_and(|c| c.ends_with('M')));
    }
}
