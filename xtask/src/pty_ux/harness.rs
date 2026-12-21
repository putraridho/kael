//! The helpers the scenarios share: running the program with plain pipes, and reading what it
//! and the fake CLI left behind.

use super::fakes::World;
use super::terminal::{bin, Pty};
use super::vt::Vt;
use super::{Fail, R};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What a finished run printed (newlines translated the way Python's text mode does) and how it ended.
pub(crate) struct Cli {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Python's universal newlines: `\r\n` and a lone `\r` both become `\n`.
fn universal_newlines(raw: Vec<u8>) -> String {
    String::from_utf8_lossy(&raw).replace("\r\n", "\n").replace('\r', "\n")
}

/// Run the program in the repo with the world's environment and no input, 30 s at most.
pub(crate) fn run_cli(w: &World, args: &[impl AsRef<str>]) -> R<Cli> {
    run_cli_with(w, args, None, None, 30)
}

/// Run the program with `env` (the world's by default) and `stdin` (none by default), at most `timeout` seconds.
pub(crate) fn run_cli_with(w: &World, args: &[impl AsRef<str>], env: Option<BTreeMap<String, String>>, stdin: Option<&str>, timeout: u64) -> R<Cli> {
    let env = env.unwrap_or_else(|| w.env(&[]));
    let mut child = Command::new(bin())
        .args(args.iter().map(|a| a.as_ref()))
        .env_clear()
        .envs(&env)
        .current_dir(&w.repo)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let writer = child.stdin.take().map(|mut pipe| {
        let input = stdin.unwrap_or("").to_string();
        std::thread::spawn(move || {
            let _ = pipe.write_all(input.as_bytes());
        })
    });
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fail(format!("{} {:?} timed out after {timeout}s", bin().display(), args.iter().map(|a| a.as_ref()).collect::<Vec<_>>())));
        }
        super::check_deadline()?;
        std::thread::sleep(Duration::from_millis(10));
    };
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    use std::os::unix::process::ExitStatusExt;
    Ok(Cli { code: status.code().unwrap_or_else(|| -status.signal().unwrap_or(0)), stdout: universal_newlines(stdout), stderr: universal_newlines(stderr) })
}

/// Fail when `text` holds an escape byte (colour was off).
pub(crate) fn expect_no_escapes(label: &str, text: &str) -> R<()> {
    if text.contains('\x1b') {
        let shown = text.replace('\x1b', "<ESC>");
        let shown: String = shown.chars().take(600).collect();
        return Err(Fail(format!("{label} has escape bytes with colour off:\n{shown}")));
    }
    Ok(())
}

/// The first row on screen: the one-line session header.
pub(crate) fn banner_line(p: &Pty) -> String {
    p.vt.screen().into_iter().find(|r| !r.trim().is_empty()).unwrap_or_default()
}

/// The project's saved permission rules (`.claude/settings.local.json`), or `None` without the file.
pub(crate) fn settings_rules(w: &World) -> R<Option<Vec<String>>> {
    let path = Path::new(&w.repo).join(".claude").join("settings.local.json");
    if !path.exists() {
        return Ok(None);
    }
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?).map_err(|e| Fail(e.to_string()))?;
    let rules = json["permissions"]["allow"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    Ok(Some(rules))
}

/// The emulated screen, row by row.
pub(crate) fn screen_text(vt: &Vt) -> String {
    vt.rows.iter().map(|row| Vt::text_of(row).trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

/// The arguments the fake CLI was last started with, one per line of `args.txt`.
pub(crate) fn cli_args(w: &World) -> R<Vec<String>> {
    Ok(std::fs::read_to_string(Path::new(&w.pids).join("args.txt"))?.split('\n').map(String::from).collect())
}

/// What follows the last `sep` in `text` (Python's `text.split(sep)[-1]`).
pub(crate) fn after_last<'a>(text: &'a str, sep: &str) -> &'a str {
    text.rsplit(sep).next().unwrap_or(text)
}

/// Python's `str.splitlines`: break at `\n`, `\r\n`, a lone `\r` and the other line boundaries.
pub(crate) fn splitlines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(std::mem::take(&mut line));
            }
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}' => lines.push(std::mem::take(&mut line)),
            c => line.push(c),
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// A file under the folder `base`, as a path string.
pub(crate) fn path_in(base: &str, rel: &str) -> String {
    Path::new(base).join(rel).to_string_lossy().into_owned()
}

/// Read the whole file as text.
pub(crate) fn read(path: &str) -> R<String> {
    Ok(std::fs::read_to_string(path)?)
}

/// The octal permission bits of a file.
pub(crate) fn mode_of(path: &str) -> R<u32> {
    use std::os::unix::fs::PermissionsExt;
    Ok(std::fs::metadata(path)?.permissions().mode() & 0o777)
}

/// Whether `path` exists.
pub(crate) fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

/// The byte position of the first `pat` in `s` as Python's `str.find` gives it (-1 when absent).
pub(crate) fn find_i(s: &str, pat: &str) -> i64 {
    s.find(pat).map(|i| i as i64).unwrap_or(-1)
}

/// The byte position of the last `pat` in `s` as Python's `str.rfind` gives it (-1 when absent).
pub(crate) fn rfind_i(s: &str, pat: &str) -> i64 {
    s.rfind(pat).map(|i| i as i64).unwrap_or(-1)
}

fn varint(buf: &[u8], at: usize) -> (u64, usize) {
    let mut value = 0u64;
    for i in 0..9 {
        let b = buf[at + i];
        if i == 8 {
            return ((value << 8) | b as u64, 9);
        }
        value = (value << 7) | (b & 0x7f) as u64;
        if b & 0x80 == 0 {
            return (value, i + 1);
        }
    }
    (value, 9)
}

fn be16(buf: &[u8], at: usize) -> usize {
    ((buf[at] as usize) << 8) | buf[at + 1] as usize
}

fn be32(buf: &[u8], at: usize) -> usize {
    (be16(buf, at) << 16) | be16(buf, at + 2)
}

/// The rows of the table b-tree rooted at `page` (1-based) and, for the schema table, the
/// `(name, rootpage)` of each table in it.
fn walk_table(db: &[u8], page_size: usize, page: usize, schema: &mut Vec<(String, usize)>, count: &mut usize) {
    let base = (page - 1) * page_size;
    let head = if page == 1 { base + 100 } else { base };
    let kind = db[head];
    let cells = be16(db, head + 3);
    match kind {
        0x05 => {
            for i in 0..cells {
                let ptr = be16(db, head + 12 + 2 * i);
                walk_table(db, page_size, be32(db, base + ptr), schema, count);
            }
            walk_table(db, page_size, be32(db, head + 8), schema, count);
        }
        0x0d => {
            *count += cells;
            for i in 0..cells {
                let mut at = base + be16(db, head + 8 + 2 * i);
                let (_, n) = varint(db, at);
                at += n;
                let (_, n) = varint(db, at);
                at += n;
                let record = at;
                let (header_len, n) = varint(db, at);
                at += n;
                let mut types = Vec::new();
                while at < record + header_len as usize {
                    let (t, n) = varint(db, at);
                    types.push(t);
                    at += n;
                }
                let size = |t: u64| match t {
                    0 | 8 | 9 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 6,
                    6 | 7 => 8,
                    t if t >= 12 && t % 2 == 0 => (t as usize - 12) / 2,
                    t if t >= 13 => (t as usize - 13) / 2,
                    _ => 0,
                };
                let mut body = record + header_len as usize;
                let mut fields: Vec<&[u8]> = Vec::new();
                for &t in types.iter().take(4) {
                    fields.push(&db[body..body + size(t)]);
                    body += size(t);
                }
                if fields.len() == 4 && fields[0] == b"table" {
                    let root = fields[3].iter().fold(0usize, |a, &b| (a << 8) | b as usize);
                    schema.push((String::from_utf8_lossy(fields[1]).into_owned(), root));
                }
            }
        }
        _ => {}
    }
}

/// How many rows the SQLite table `table` holds (read straight from the database file, since no
/// SQLite library is linked: a table b-tree is walked and its cells counted).
pub(crate) fn sqlite_row_count(db_path: &str, table: &str) -> R<usize> {
    let db = std::fs::read(db_path)?;
    if db.len() < 100 {
        return Ok(0);
    }
    let page_size = match be16(&db, 16) {
        1 => 65536,
        n => n,
    };
    let (mut schema, mut ignored) = (Vec::new(), 0);
    walk_table(&db, page_size, 1, &mut schema, &mut ignored);
    let Some((_, root)) = schema.into_iter().find(|(name, _)| name == table) else {
        return Ok(0);
    };
    let (mut none, mut count) = (Vec::new(), 0);
    walk_table(&db, page_size, root, &mut none, &mut count);
    Ok(count)
}

/// Press a key at a card once it has been up long enough to be read.
pub(crate) fn answer_card(p: &mut Pty, key: &str) -> R {
    p.settle(0.35)?;
    p.send(key)
}

/// The control response the host (Kael) sent the fake CLI (`reply.json`): the message's `response` member.
pub(crate) fn host_reply(w: &World) -> R<serde_json::Value> {
    let text = std::fs::read_to_string(Path::new(&w.pids).join("reply.json"))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| Fail(format!("reply.json: {e}")))?;
    Ok(json["response"].clone())
}
