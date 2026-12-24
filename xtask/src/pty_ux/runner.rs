//! The runner: selection, parallel execution, the pass cache, and the entry point.

use super::fakes::{start_jev, World, SCENARIO_TIMEOUT};
use super::scenarios;
use super::terminal::bin;
use super::{set_deadline, Scenario};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

/// A 1-indexed shard `K/N` (`1 <= K <= N`) for splitting scenarios across CI jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shard {
    index: usize,
    total: usize,
}

impl Shard {
    fn label(self) -> String {
        format!(" (shard {}/{})", self.index, self.total)
    }
}

/// Parse a `K/N` shard specification (`1 <= K <= N`). Empty or whitespace-only strings return `Ok(None)`.
fn parse_shard(raw: &str) -> anyhow::Result<Option<Shard>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let Some((k_str, n_str)) = trimmed.split_once('/') else {
        anyhow::bail!("invalid JEV_PTY_SHARD '{raw}': expected K/N");
    };
    let index: usize = k_str
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid JEV_PTY_SHARD '{raw}': shard index K must be a positive integer"))?;
    let total: usize = n_str
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid JEV_PTY_SHARD '{raw}': total shard count N must be a positive integer"))?;
    if total == 0 {
        anyhow::bail!("invalid JEV_PTY_SHARD '{raw}': total shard count N must be >= 1");
    }
    if index == 0 || index > total {
        anyhow::bail!("invalid JEV_PTY_SHARD '{raw}': shard index K must satisfy 1 <= K <= {total}");
    }
    Ok(Some(Shard { index, total }))
}

fn shard_from_env() -> anyhow::Result<Option<Shard>> {
    match std::env::var("JEV_PTY_SHARD") {
        Ok(raw) => parse_shard(&raw),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(e) => anyhow::bail!("failed to read JEV_PTY_SHARD: {e}"),
    }
}

/// Partition items deterministically across shards using round-robin (`i % N == K - 1`).
fn partition_shard<T: Copy>(items: &[T], shard: Shard) -> Vec<T> {
    items
        .iter()
        .copied()
        .enumerate()
        .filter(|(i, _)| i % shard.total == shard.index - 1)
        .map(|(_, item)| item)
        .collect()
}

/// How many scenarios run at once: `JEV_PTY_JOBS`, else 4 (or fewer on a small machine). Every
/// scenario has its own home, repo and terminal, so they do not share anything.
fn jobs_wanted() -> usize {
    match std::env::var("JEV_PTY_JOBS").ok().and_then(|v| v.trim().parse::<i64>().ok()) {
        Some(n) => n.max(1) as usize,
        None => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 4),
    }
}

fn hex16(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The scenarios that already passed on this exact binary: `target/pty-pass-<binary hash>/`
/// holds one file per scenario, keyed by its name and the hash of this xtask executable (Rust
/// has no source to hash per scenario, so any rebuilt xtask starts the cache empty, which is
/// the safe side). Another `code` build starts empty too. `JEV_PTY_FRESH=1` ignores it.
struct PassCache {
    root: PathBuf,
    suite: String,
}

impl PassCache {
    fn open() -> std::io::Result<PassCache> {
        let target = crate::util::root().join("target");
        let binary = hex16(&std::fs::read(bin())?);
        let root = target.join(format!("pty-pass-{binary}"));
        std::fs::create_dir_all(&root)?;
        for entry in std::fs::read_dir(&target)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("pty-pass-") && entry.path() != root {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let suite = hex16(&std::fs::read(std::env::current_exe()?)?);
        Ok(PassCache { root, suite })
    }

    fn key(&self, s: &Scenario) -> PathBuf {
        self.root.join(hex16(format!("{}\0{}", s.name, self.suite).as_bytes()))
    }
}

fn display_name(s: &Scenario) -> String {
    s.name.replace('_', " ")
}

/// Run one scenario in this process, print its result line, and say whether it passed.
fn run_one(s: &Scenario, jev_url: &str) -> bool {
    let name = display_name(s);
    let started = Instant::now();
    set_deadline(Some(SCENARIO_TIMEOUT));
    let world_name: String = s.name.chars().take(12).collect();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| World::new(jev_url, &world_name).and_then(|w| (s.run)(&w))));
    set_deadline(None);
    match outcome {
        Ok(Ok(())) => {
            println!("ok    {name} ({:.1}s)", started.elapsed().as_secs_f64());
            true
        }
        Ok(Err(e)) => {
            println!("{}", format!("FAIL  {name}\n      {}", e.0).replace('\n', "\n      "));
            false
        }
        Err(panic) => {
            let why = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            println!("FAIL  {name}\npanicked: {why}");
            false
        }
    }
}

/// Each scenario in its own process (`=name` selects exactly one), `jobs` at a time; the results
/// print in the scenario order, as a serial run would.
fn run_parallel(selected: &[&Scenario], jobs: usize, shard: Option<Shard>) -> anyhow::Result<i32> {
    let cache = PassCache::open()?;
    let fresh = std::env::var("JEV_PTY_FRESH").map(|v| !v.is_empty() && v != "0").unwrap_or(false);
    let skipped = if fresh { 0 } else { selected.iter().filter(|s| cache.key(s).exists()).count() };
    let todo: Vec<&Scenario> = selected.iter().copied().filter(|s| fresh || !cache.key(s).exists()).collect();
    let exe = std::env::current_exe()?;
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, i32, String, f64)>();
    let mut failures = 0;
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(todo.len()) {
            let tx = tx.clone();
            let (todo, next, exe) = (&todo, &next, &exe);
            scope.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(s) = todo.get(i) else { break };
                let started = Instant::now();
                let out = Command::new(exe)
                    .args(["pty", &format!("={}", s.name)])
                    .env("JEV_PTY_JOBS", "1")
                    .env_remove("JEV_PTY_SHARD")
                    .output();
                let (code, text) = match out {
                    Ok(o) => (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))),
                    Err(e) => (-1, e.to_string()),
                };
                let _ = tx.send((i, code, text, started.elapsed().as_secs_f64()));
            });
        }
        drop(tx);
        let mut waiting = std::collections::BTreeMap::new();
        let mut want = 0;
        for result in rx {
            waiting.insert(result.0, result);
            while let Some((i, code, out, took)) = waiting.remove(&want) {
                want += 1;
                let s = todo[i];
                if code == 0 {
                    let _ = std::fs::File::create(cache.key(s));
                }
                let lines: Vec<&str> = out.lines().filter(|l| !l.trim().is_empty() && !l.contains("scenarios passed")).collect();
                if code == 0 {
                    match lines.first() {
                        Some(l) => println!("{l}"),
                        None => println!("ok    {} ({took:.1}s)", display_name(s)),
                    }
                } else {
                    failures += 1;
                    if lines.is_empty() {
                        println!("FAIL  {}\n      exit {code}", display_name(s));
                    } else {
                        println!("{}", lines.join("\n"));
                    }
                }
            }
        }
    });
    let shard_note = shard.map(Shard::label).unwrap_or_default();
    let note = if skipped > 0 { format!(" ({skipped} unchanged since they last passed on this build; JEV_PTY_FRESH=1 runs them)") } else { String::new() };
    println!("\n{}/{} scenarios passed{shard_note}{note}", selected.len() - failures, selected.len());
    Ok(if failures > 0 { 1 } else { 0 })
}

pub(super) fn main(args: &[String]) -> anyhow::Result<i32> {
    if !bin().exists() {
        eprintln!("missing {}: run `cargo build --bin code --bin delegate_mcp` first", bin().display());
        return Ok(2);
    }
    let shard = shard_from_env()?;
    let all = scenarios::all();
    let exact: Vec<&str> = args.iter().filter_map(|w| w.strip_prefix('=')).collect();
    let wanted: Vec<&String> = if exact.is_empty() { args.iter().collect() } else { Vec::new() };
    let selected: Vec<&Scenario> = all
        .iter()
        .filter(|s| {
            let spaced = s.name.replace('_', " ");
            if !exact.is_empty() {
                exact.contains(&s.name)
            } else {
                wanted.is_empty() || wanted.iter().any(|w| s.name.contains(w.as_str()) || spaced.contains(w.as_str()))
            }
        })
        .collect();
    if selected.is_empty() {
        eprintln!("no scenario matches {}", args.join(" "));
        return Ok(1);
    }
    let selected = match shard {
        Some(s) => partition_shard(&selected, s),
        None => selected,
    };
    if selected.is_empty() {
        if let Some(s) = shard {
            println!("0/0 scenarios passed{}", s.label());
            return Ok(0);
        }
    }
    let jobs = jobs_wanted();
    if selected.len() > 1 && jobs > 1 {
        return run_parallel(&selected, jobs, shard);
    }
    let jev = start_jev()?;
    let url = jev.url();
    let mut failures = 0;
    for s in &selected {
        if !run_one(s, &url) {
            failures += 1;
        }
    }
    let shard_note = shard.map(Shard::label).unwrap_or_default();
    println!("\n{}/{} scenarios passed{shard_note}", selected.len() - failures, selected.len());
    Ok(if failures > 0 { 1 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_shard_accepts_valid_and_empty_specs() {
        assert_eq!(parse_shard("").unwrap(), None);
        assert_eq!(parse_shard("   ").unwrap(), None);
        assert_eq!(parse_shard("1/4").unwrap(), Some(Shard { index: 1, total: 4 }));
        assert_eq!(parse_shard("4/4").unwrap(), Some(Shard { index: 4, total: 4 }));
        assert_eq!(parse_shard(" 2 / 5 ").unwrap(), Some(Shard { index: 2, total: 5 }));
        assert_eq!(parse_shard("1/1").unwrap(), Some(Shard { index: 1, total: 1 }));
    }

    #[test]
    fn parse_shard_rejects_invalid_and_out_of_range_specs() {
        for bad in ["0/4", "5/4", "1/0", "0/0", "foo", "1/2/3", "1/", "/4", "-1/4"] {
            assert!(parse_shard(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn partition_shard_covers_every_item_once_with_balanced_sizes() {
        let items: Vec<usize> = (0..10).collect();
        let mut seen = Vec::new();
        let mut sizes = Vec::new();
        for k in 1..=4 {
            let part = partition_shard(&items, Shard { index: k, total: 4 });
            sizes.push(part.len());
            seen.extend(part);
        }
        assert_eq!(sizes, vec![3, 3, 2, 2]);
        seen.sort_unstable();
        assert_eq!(seen, items);
    }

    #[test]
    fn partition_shard_allows_empty_shards_when_fewer_items_than_shards() {
        let items = vec![10, 20];
        assert_eq!(partition_shard(&items, Shard { index: 1, total: 4 }), vec![10]);
        assert_eq!(partition_shard(&items, Shard { index: 2, total: 4 }), vec![20]);
        assert!(partition_shard(&items, Shard { index: 3, total: 4 }).is_empty());
        assert!(partition_shard(&items, Shard { index: 4, total: 4 }).is_empty());
    }
}
