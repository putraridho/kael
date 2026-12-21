//! `cargo xtask orch-report [--since YYYY-MM-DD] [--state DIR] [--exclude PREFIX]`: does orchestrate
//! mode save money? Also sums up Kael's worker attempts (`orchestration.jsonl`): how they landed,
//! which models ran them, how long they took.
//!
//! Reads the gateway logs and compares each orchestrated task's actual cost with the same tokens
//! priced as if Sonnet had done all of it. A task is the typed prompt plus the follow-up turns
//! (subagent hand-backs, the planner's review) up to the user's next prompt.
//!
//! Costs are in Sonnet-equivalent units, from assumed price ratios (below), not a bill. The
//! counterfactual keeps the tokens the orchestrated turn actually used, so it does not know if Sonnet
//! alone would have needed fewer or more; read the result as an estimate, and watch the quality
//! columns next to it.

use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Relative price per token type, Anthropic's usual ratios (input = 1).
const IN: f64 = 1.0;
const CACHE_WRITE: f64 = 1.25;
const CACHE_WRITE_1H: f64 = 2.0;
const CACHE_READ: f64 = 0.1;
const OUT: f64 = 5.0;
/// Relative price per model family, Sonnet = 1, as Claude Code's own cost estimate (`claude -p`
/// total_cost_usd) prices the same calls: Opus 2.0x, Fable 4.0x, Haiku ~0.05x. Measured 2026-11-16
/// with small prompts; an estimate, not a bill.
const FAMILY: [(&str, f64); 4] = [("opus", 2.0), ("fable", 4.0), ("sonnet", 1.0), ("haiku", 0.05)];
/// Fewer orchestrated turns than this is an anecdote, not a result.
const MIN_TURNS: usize = 10;
/// How far under the cutoff still counts as "just under".
const NEAR_MISS_BAND: f64 = 0.15;

type Row = serde_json::Map<String, Value>;

fn family_price(model: Option<&Value>) -> f64 {
    let model = model.and_then(Value::as_str).unwrap_or("");
    FAMILY.iter().find(|(f, _)| model.contains(f)).map_or(1.0, |(_, p)| *p)
}

/// Python's truthiness of a JSON value.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Jev judged this prompt a sequence of dependent steps, so it is never orchestrated. Rows from
/// before the veto existed have no `vetoed` field and were never vetoed.
fn is_vetoed(check: &Row) -> bool {
    truthy(check.get("vetoed"))
}

/// A real number (not a bool, not missing or null), else `None`.
fn number(v: Option<&Value>) -> Option<f64> {
    v.filter(|v| v.is_number()).and_then(Value::as_f64)
}

/// The raw `multi_part_p` of a check, or `None` when the row has no number for it (Jev failed or
/// timed out). Such a row is never a near miss or a veto: there is nothing to rank.
fn score(check: &Row) -> Option<f64> {
    number(check.get("multi_part_p"))
}

/// Checks that did not trigger but whose raw multi-part judgment came close, by raw `multi_part_p`
/// (what Jev said, before the veto; old rows only have that field). Vetoed checks are left out:
/// `vetoes` lists them, and their raw score is high on purpose.
fn near_misses<'a>(checks: &[&'a Row], cutoff: f64) -> Vec<&'a Row> {
    checks
        .iter()
        .copied()
        .filter(|c| !truthy(c.get("trigger")) && !is_vetoed(c) && score(c).is_some_and(|s| s >= cutoff - NEAR_MISS_BAND))
        .collect()
}

/// Prompts the sequential veto actually held back: a sequence whose raw `multi_part_p` reached the
/// row's cutoff (a sequence that scored low was never going to trigger). Highest raw score first.
fn vetoes<'a>(checks: &[&'a Row]) -> Vec<&'a Row> {
    let mut held: Vec<&Row> = checks
        .iter()
        .copied()
        .filter(|c| is_vetoed(c) && matches!((score(c), number(c.get("cutoff"))), (Some(s), Some(cut)) if s >= cut))
        .collect();
    held.sort_by(|a, b| score(b).partial_cmp(&score(a)).unwrap_or(std::cmp::Ordering::Equal));
    held
}

/// Cache writes kept for an hour (2x input), as the gateway's turn log or the API's nested
/// `cache_creation` reports them; the rest of the writes are five-minute (1.25x).
fn write_1h(u: &Row) -> f64 {
    let n = |k: &str| number(u.get(k));
    let nested = u.get("cache_creation").and_then(Value::as_object).and_then(|c| number(c.get("ephemeral_1h_input_tokens"))).unwrap_or(0.0);
    n("cache_creation_1h_input_tokens").unwrap_or(nested).min(n("cache_creation_input_tokens").unwrap_or(0.0))
}

fn tokens_cost(u: &Row) -> f64 {
    let n = |k: &str| number(u.get(k)).unwrap_or(0.0);
    n("input_tokens") * IN
        + (n("cache_creation_input_tokens") - write_1h(u)) * CACHE_WRITE
        + write_1h(u) * CACHE_WRITE_1H
        + n("cache_read_input_tokens") * CACHE_READ
        + n("output_tokens") * OUT
}

/// Python's `repr` of a JSON value (a `str` in single quotes unless it holds one).
fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => n.as_f64().filter(|_| n.is_f64()).map_or_else(|| n.to_string(), |f| format!("{f:?}")),
        Value::String(s) => py_str_repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}: {}", py_str_repr(k), py_repr(v))).collect::<Vec<_>>().join(", ")),
    }
}

fn py_str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python's `str` of a JSON value.
fn py_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(other) => py_repr(other),
        None => "None".into(),
    }
}

/// The first `n` characters (Python slicing).
fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A Python `Counter`: keys in first-seen order.
#[derive(Default)]
struct Counter(Vec<(Value, usize)>);

impl Counter {
    fn add(&mut self, key: Value) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => self.0.push((key, 1)),
        }
    }

    #[cfg(test)]
    fn count(&self, key: &Value) -> usize {
        self.0.iter().find(|(k, _)| k == key).map_or(0, |(_, n)| *n)
    }

    /// Highest count first, ties in first-seen order.
    fn most_common(&self) -> Vec<&(Value, usize)> {
        let mut all: Vec<_> = self.0.iter().collect();
        all.sort_by_key(|e| std::cmp::Reverse(e.1));
        all
    }

    fn repr(entries: &[&(Value, usize)]) -> String {
        format!("{{{}}}", entries.iter().map(|(k, n)| format!("{}: {n}", py_repr(k))).collect::<Vec<_>>().join(", "))
    }

    fn repr_common(&self) -> String {
        Self::repr(&self.most_common())
    }

    fn repr_in_order(&self) -> String {
        Self::repr(&self.0.iter().collect::<Vec<_>>())
    }
}

/// `statistics.median`.
fn median(values: &[f64]) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

struct WorkerSummary {
    attempts: usize,
    ok: usize,
    read_only: usize,
    landings: Counter,
    errors: Counter,
    models: Counter,
    median_wall_s: Option<f64>,
    /// Failed attempts that reported no usage: a CLI was started and nothing came of it.
    wasted: usize,
    /// What the attempts used, in [`code_usage_cost`] units.
    cost: f64,
}

/// What Kael logs as `usage` (`input_tokens` already counts the cached part), in the same
/// relative units as [`tokens_cost`]: uncached input 1, cached input 0.1, output 5. Unpriced by
/// model, so it compares planner with workers by tokens, not by bill.
fn code_usage_cost(usage: Option<&Value>) -> f64 {
    let Some(usage) = usage.and_then(Value::as_object) else { return 0.0 };
    let n = |k: &str| number(usage.get(k)).unwrap_or(0.0);
    let cached = n("cached_input_tokens");
    (n("input_tokens") - cached).max(0.0) * IN + cached * CACHE_READ + n("output_tokens") * OUT
}

/// What Kael's turns cost (`code-turns.jsonl`): the planner's orchestrated turns, set against
/// the workers' attempts, and the average of an ordinary turn for scale.
struct PlannerSplit {
    turns: usize,
    planner: f64,
    plain_turns: usize,
    plain: f64,
}

fn planner_split(turns: &[Row]) -> PlannerSplit {
    let orchestrated = |r: &&Row| r.get("orchestrated") == Some(&Value::Bool(true));
    let planner: Vec<&Row> = turns.iter().filter(orchestrated).collect();
    let plain: Vec<&Row> = turns.iter().filter(|r| !orchestrated(r)).collect();
    let total = |rows: &[&Row]| rows.iter().map(|r| code_usage_cost(r.get("usage"))).sum();
    PlannerSplit { turns: planner.len(), planner: total(&planner), plain_turns: plain.len(), plain: total(&plain) }
}

fn print_planner_split(out: &mut String, split: &PlannerSplit, workers: f64) {
    if split.turns == 0 {
        return;
    }
    let total = split.planner + workers;
    let share = if total > 0.0 { split.planner / total } else { 0.0 };
    let per_turn = |cost: f64, turns: usize| if turns > 0 { cost / turns as f64 } else { 0.0 };
    let _ = writeln!(
        out,
        "Kael orchestrated cost (units: uncached in 1, cached in 0.1, out 5): planner {} over {} turns, workers {}, planner share {}",
        comma(split.planner, 0).trim(),
        split.turns,
        comma(workers, 0).trim(),
        percent(share, 0).trim()
    );
    let _ = writeln!(
        out,
        "  per turn: orchestrated planner {}, ordinary turn {} ({} turns)",
        comma(per_turn(split.planner, split.turns), 0).trim(),
        comma(per_turn(split.plain, split.plain_turns), 0).trim(),
        split.plain_turns
    );
}

/// Kael's worker attempts (`orchestration.jsonl`, one row per attempt) summed up: how many, how
/// many answered, how each landed (`tests_passed`, `review_tests_failed`, ...; rows from before
/// landings were logged count as `unknown`), per worker model, and the median wall time. Rows that
/// are not worker attempts are skipped.
fn worker_summary(rows: &[Row]) -> WorkerSummary {
    let rows: Vec<&Row> = rows.iter().filter(|r| r.get("kind").and_then(Value::as_str) == Some("delegate")).collect();
    let walls: Vec<f64> = rows.iter().filter_map(|r| number(r.get("wall_ms"))).collect();
    let is_true = |r: &Row, k: &str| r.get(k) == Some(&Value::Bool(true));
    let mut s = WorkerSummary {
        attempts: rows.len(),
        ok: rows.iter().filter(|r| is_true(r, "ok")).count(),
        read_only: rows.iter().filter(|r| is_true(r, "read_only")).count(),
        landings: Counter::default(),
        errors: Counter::default(),
        models: Counter::default(),
        median_wall_s: (!walls.is_empty()).then(|| median(&walls) / 1000.0),
        wasted: rows.iter().filter(|r| !is_true(r, "ok") && !truthy(r.get("usage"))).count(),
        cost: rows.iter().map(|r| code_usage_cost(r.get("usage"))).sum(),
    };
    for r in &rows {
        let landing = if truthy(r.get("landing")) { r["landing"].clone() } else { Value::from("unknown") };
        s.landings.add(landing);
        let pick = |k: &str| if truthy(r.get(k)) { py_str(r.get(k)) } else { "?".into() };
        s.models.add(Value::from(format!("{}:{}", pick("provider"), pick("model"))));
        if !is_true(r, "ok") && truthy(r.get("error_kind")) {
            s.errors.add(r["error_kind"].clone());
        }
    }
    s
}

fn print_workers(out: &mut String, s: &WorkerSummary) {
    if s.attempts == 0 {
        return;
    }
    let median = s.median_wall_s.map_or(String::new(), |m| format!(", median {m:.0}s"));
    let _ = writeln!(out, "Kael workers: {} attempts, {} answered, {} read-only{median}", s.attempts, s.ok, s.read_only);
    let _ = writeln!(out, "  landed: {}", s.landings.repr_common());
    if !s.errors.0.is_empty() {
        let _ = writeln!(out, "  failed: {}", s.errors.repr_common());
    }
    if s.wasted > 0 {
        let _ = writeln!(out, "  wasted: {} of {} attempts failed without using a token (a login, a permission or a folder, not the model)", s.wasted, s.attempts);
    }
    let _ = writeln!(out, "  models: {}", s.models.repr_common());
}

/// The JSON objects of a log, one per line; unreadable lines and a missing file are skipped.
fn read_jsonl(path: &str) -> Vec<Row> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|l| match serde_json::from_str::<Value>(l) {
            Ok(Value::Object(o)) => Some(o),
            _ => None,
        })
        .collect()
}

/// `n` with thousands separators and no decimals (`{n:,.0f}`), right-aligned to `width`.
fn comma(n: f64, width: usize) -> String {
    let s = format!("{:.0}", n.abs());
    let mut grouped = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if n.is_sign_negative() { "-" } else { "" };
    format!("{:>width$}", format!("{sign}{grouped}"))
}

/// `{x:{width}.0%}`.
fn percent(x: f64, width: usize) -> String {
    format!("{:>width$}", format!("{:.0}%", x * 100.0))
}

/// What the command line asked for.
struct Options {
    state: String,
    since: String,
    exclude: Vec<String>,
}

const USAGE: &str = "usage: orch-report [-h] [--state STATE] [--since SINCE] [--exclude PREFIX]";

/// argparse's behaviour for these three options: `--opt value`, `--opt=value`, unique prefixes.
fn parse(args: &[String]) -> Result<Options, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut o = Options { state: crate::util::state_folder(&std::path::Path::new(&home).join(".local/state")).display().to_string(), since: String::new(), exclude: Vec::new() };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if arg == "-h" || arg == "--help" {
            return Err(format!("{USAGE}\n\noptions:\n  --state STATE\n  --since SINCE\n  --exclude PREFIX  ignore sessions whose id starts with PREFIX (repeatable), e.g. test traffic"));
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let matches: Vec<&str> = ["--state", "--since", "--exclude"].into_iter().filter(|o| name.len() > 2 && o.starts_with(name)).collect();
        let [flag] = matches[..] else {
            return Err(format!("{USAGE}\norch-report: error: unrecognized arguments: {arg}"));
        };
        let value = match inline {
            Some(v) => v,
            None => {
                i += 1;
                args.get(i - 1).cloned().ok_or_else(|| format!("{USAGE}\norch-report: error: argument {flag}: expected one argument"))?
            }
        };
        match flag {
            "--state" => o.state = value,
            "--since" => o.since = value,
            _ => o.exclude.push(value),
        }
    }
    Ok(o)
}

/// `datetime.fromisoformat(s).timestamp() * 1000` for a local date, optionally with a time of day.
fn since_ms(s: &str) -> Result<f64, String> {
    let bad = || format!("Invalid isoformat string: {}", py_str_repr(s));
    let (date, time) = match s.split_once(['T', ' ']) {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let d: Vec<&str> = date.split('-').collect();
    let [y, m, day] = d[..] else { return Err(bad()) };
    let int = |v: &str| v.parse::<i32>().map_err(|_| bad());
    let (mut hh, mut mm, mut ss, mut frac) = (0, 0, 0, 0.0);
    if let Some(t) = time {
        let (clock, fraction) = t.split_once('.').map_or((t, ""), |(c, f)| (c, f));
        let parts: Vec<&str> = clock.split(':').collect();
        hh = int(parts[0])?;
        mm = parts.get(1).map_or(Ok(0), |p| int(p))?;
        ss = parts.get(2).map_or(Ok(0), |p| int(p))?;
        if !fraction.is_empty() {
            frac = format!("0.{fraction}").parse().map_err(|_| bad())?;
        }
    }
    // SAFETY: `tm` is zeroed and fully initialised before `mktime` reads it.
    let secs = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = int(y)? - 1900;
        tm.tm_mon = int(m)? - 1;
        tm.tm_mday = int(day)?;
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (hh, mm, ss, -1);
        libc::mktime(&mut tm)
    };
    Ok((secs as f64 + frac) * 1000.0)
}

struct Task<'a> {
    turn: &'a Row,
    turns: Vec<&'a Row>,
    session: String,
}

/// A task with the usage rows of all its turns.
type TaskRows<'a> = (&'a Task<'a>, Vec<&'a Row>);

fn key(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => "\u{0}none".into(),
        Some(other) => format!("\u{0}{other}"),
    }
}

fn at_least(row: &Row, field: &str, scale: f64, since: f64) -> bool {
    number(row.get(field)).unwrap_or(0.0) * scale >= since
}

fn run(o: &Options, out: &mut String) -> Result<i32, String> {
    let since = if o.since.is_empty() { 0.0 } else { since_ms(&o.since)? };
    let keep = |s: Option<&Value>| {
        let s = if truthy(s) { py_str(s) } else { String::new() };
        !o.exclude.iter().any(|x| s.starts_with(x.as_str()))
    };
    let state = &o.state;
    let mut turns: Vec<Row> = read_jsonl(&format!("{state}/turns.jsonl")).into_iter().filter(|t| at_least(t, "ts_ms", 1.0, since) && keep(t.get("session"))).collect();
    let mut by_turn: HashMap<(String, String), Vec<Row>> = HashMap::new();
    for r in read_jsonl(&format!("{state}/usage.jsonl.1")).into_iter().chain(read_jsonl(&format!("{state}/usage.jsonl"))) {
        if truthy(r.get("usage")) && truthy(r.get("prompt_id")) && at_least(&r, "ts_ms", 1.0, since) && keep(r.get("session")) {
            by_turn.entry((key(r.get("session")), key(r.get("prompt_id")))).or_default().push(r);
        }
    }
    let cost = |rows: &[&Row]| -> (f64, f64) {
        let usage = |r: &Row| r.get("usage").and_then(Value::as_object).map_or(0.0, tokens_cost);
        let actual = rows.iter().map(|r| usage(r) * family_price(r.get("model"))).sum();
        (actual, rows.iter().map(|r| usage(r)).sum())
    };

    let typed: std::collections::HashSet<(String, String)> =
        read_jsonl(&format!("{state}/gateway.jsonl")).iter().map(|g| (key(g.get("session")), key(g.get("prompt_id")))).collect();
    turns.sort_by(|a, b| number(a.get("ts_ms")).unwrap_or(0.0).partial_cmp(&number(b.get("ts_ms")).unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    let mut tasks: Vec<Task> = Vec::new();
    for t in &turns {
        if !truthy(t.get("prompt_id")) {
            continue;
        }
        let session = key(t.get("session"));
        if typed.contains(&(session.clone(), key(t.get("prompt_id")))) {
            tasks.push(Task { turn: t, turns: vec![t], session });
        } else if let Some(current) = tasks.last_mut().filter(|c| c.session == session) {
            current.turns.push(t);
        }
    }
    let (mut orch, mut other): (Vec<TaskRows>, Vec<TaskRows>) = (Vec::new(), Vec::new());
    for k in &tasks {
        let rows: Vec<&Row> = k.turns.iter().flat_map(|t| by_turn.get(&(key(t.get("session")), key(t.get("prompt_id")))).into_iter().flatten()).collect();
        if rows.is_empty() {
            continue;
        }
        let reason = k.turn.get("decision").and_then(Value::as_object).and_then(|d| d.get("reason")).and_then(Value::as_str);
        if reason == Some("orchestrate") { &mut orch } else { &mut other }.push((k, rows));
    }

    let logged: Vec<Row> = read_jsonl(&format!("{state}/orch.jsonl")).into_iter().filter(|c| at_least(c, "ts", 1000.0, since) && keep(c.get("session"))).collect();
    let is_worker = |c: &Row| c.get("kind").and_then(Value::as_str) == Some("worker");
    let checks: Vec<&Row> = logged.iter().filter(|c| !is_worker(c)).collect();
    let workers: Vec<&Row> = logged.iter().filter(|c| is_worker(c)).collect();
    let cutoff = checks.last().and_then(|c| c.get("cutoff"));
    let not_opus = checks.iter().filter(|c| truthy(c.get("skipped"))).count();
    if not_opus > 0 {
        let _ = writeln!(out, "multi-part prompts left on normal routing because it would not use Opus: {not_opus}");
    }
    let triggered = checks.iter().filter(|c| truthy(c.get("trigger"))).count();
    let shown_cutoff = if truthy(cutoff) { format!(" (cutoff {})", py_str(cutoff)) } else { String::new() };
    let _ = writeln!(out, "orchestrate checks: {}, triggered: {triggered}{shown_cutoff}", checks.len());
    if let Some(cut) = number(cutoff).filter(|_| truthy(cutoff)) {
        let near = near_misses(&checks, cut);
        let _ = writeln!(out, "  just under the cutoff (within {NEAR_MISS_BAND}, raw multi_part, vetoes excluded): {}", near.len());
        for c in near.iter().take(5) {
            let _ = writeln!(out, "    p={:.2}  {}", score(c).unwrap_or(0.0), py_str_repr(&head(&prompt_of(c), 80)));
        }
    }
    let held = vetoes(&checks);
    if !held.is_empty() {
        let _ = writeln!(out, "  multi-part prompts the sequence veto kept on one thread: {}", held.len());
        for c in held.iter().take(5) {
            let seq = number(c.get("sequential_p")).map_or("-".to_string(), |s| format!("{s:.2}"));
            let _ = writeln!(out, "    multi_part={:.2} sequential={seq}  {}", score(c).unwrap_or(0.0), py_str_repr(&head(&prompt_of(c), 80)));
        }
    }

    if !workers.is_empty() {
        let mut picked = Counter::default();
        for w in &workers {
            picked.add(if truthy(w.get("model")) { w["model"].clone() } else { Value::from("planner's choice") });
        }
        let _ = writeln!(out, "worker models picked by Jev: {}", picked.repr_in_order());
    }
    let mut planners = Counter::default();
    for c in checks.iter().filter(|c| truthy(c.get("trigger"))) {
        planners.add(c.get("planner").cloned().unwrap_or(Value::Null));
    }
    if !planners.0.is_empty() {
        let _ = writeln!(out, "planner models picked by Jev: {}", planners.repr_in_order());
    }
    let attempts: Vec<Row> = read_jsonl(&format!("{state}/orchestration.jsonl")).into_iter().filter(|r| at_least(r, "ts_ms", 1.0, since) && keep(r.get("session"))).collect();
    let worker_totals = worker_summary(&attempts);
    print_workers(out, &worker_totals);
    let code_turns: Vec<Row> = read_jsonl(&format!("{state}/code-turns.jsonl")).into_iter().filter(|r| at_least(r, "ts_ms", 1.0, since) && keep(r.get("session"))).collect();
    print_planner_split(out, &planner_split(&code_turns), worker_totals.cost);

    let _ = writeln!(out, "\norchestrated tasks with usage: {}", orch.len());
    if orch.is_empty() {
        out.push_str("nothing to compare yet.\n");
        return Ok(0);
    }

    struct Line<'a> {
        task: &'a Task<'a>,
        actual: f64,
        sonnet: f64,
        main_cost: f64,
        delegated: bool,
        ended: String,
    }
    let (mut lines, mut tot_a, mut tot_s, mut delegated, mut clean) = (Vec::new(), 0.0, 0.0, 0, 0);
    for (k, rows) in &orch {
        let (actual, sonnet) = cost(rows);
        let main_cost: f64 = rows
            .iter()
            .filter(|r| r.get("class").and_then(Value::as_str) == Some("main"))
            .map(|r| r.get("usage").and_then(Value::as_object).map_or(0.0, tokens_cost) * family_price(r.get("model")))
            .sum();
        let tools = k.turn.get("tools").and_then(Value::as_object);
        let did_delegate = tools.is_some_and(|t| truthy(t.get("Agent")) || truthy(t.get("Task")));
        let ended = k.turns.last().and_then(|t| t.get("ended"));
        delegated += usize::from(did_delegate);
        clean += usize::from(ended.and_then(Value::as_str) == Some("end_turn"));
        tot_a += actual;
        tot_s += sonnet;
        lines.push(Line { task: k, actual, sonnet, main_cost, delegated: did_delegate, ended: py_str(ended) });
    }

    let _ = writeln!(out, "\n{:18} {:>5} {:>12} {:>12} {:>8} {:>9} deleg  ended", "task", "turns", "actual", "as-Sonnet", "saving", "planner%");
    for l in &lines {
        let t = l.task.turn;
        let saving = if l.sonnet != 0.0 { 1.0 - l.actual / l.sonnet } else { 0.0 };
        let planner = if l.actual != 0.0 { l.main_cost / l.actual } else { 0.0 };
        let id = format!("{}…{:9}", head(&py_str(t.get("prompt_id")), 8), head(&py_str(t.get("session")), 6));
        let _ = writeln!(
            out,
            "{id} {:5} {} {} {} {} {:5}  {}",
            l.task.turns.len(),
            comma(l.actual, 12),
            comma(l.sonnet, 12),
            percent(saving, 8),
            percent(planner, 9),
            if l.delegated { "yes" } else { "NO " },
            l.ended
        );
    }

    out.push_str("\nparallelism (Agent calls per planner message):\n");
    for (k, rows) in &orch {
        let batches: Vec<usize> = rows
            .iter()
            .filter(|r| r.get("class").and_then(Value::as_str) == Some("main"))
            .map(|r| r.get("tools_called").and_then(Value::as_array).map_or(0, |a| a.iter().filter(|x| x.as_str() == Some("Agent")).count()))
            .filter(|b| *b > 0)
            .collect();
        let calls: usize = batches.iter().sum();
        let largest = batches.iter().copied().max().unwrap_or(0);
        let verdict = if calls > 0 && largest > 1 {
            "parallel"
        } else if calls > 1 {
            "ONE AT A TIME"
        } else {
            "single step"
        };
        let _ = writeln!(out, "  {}…: {calls} Agent calls in {} message(s), largest batch {largest} -> {verdict}", head(&py_str(k.turn.get("prompt_id")), 8), batches.len());
    }

    let saving = if tot_s != 0.0 { (1.0 - tot_a / tot_s).abs() } else { 0.0 };
    let _ = writeln!(
        out,
        "\ntotal actual {} vs as-Sonnet {}: {} {} (Sonnet-equivalent units)",
        comma(tot_a, 0),
        comma(tot_s, 0),
        if tot_a < tot_s { "saves" } else { "COSTS" },
        percent(saving, 0)
    );
    let _ = writeln!(out, "planner delegated (Agent call, first turn): {delegated}/{}; last turn ended normally: {clean}/{}", orch.len(), orch.len());

    let sizes: Vec<f64> = other.iter_mut().filter(|(_, r)| r.len() >= 20).map(|(_, r)| cost(r).0).collect();
    if !sizes.is_empty() {
        let actuals: Vec<f64> = lines.iter().map(|l| l.actual).collect();
        let _ = writeln!(out, "ordinary tasks with 20+ requests: {}, median cost {} (orchestrated median {})", sizes.len(), comma(median(&sizes), 0), comma(median(&actuals), 0));
    }

    if orch.len() < MIN_TURNS {
        let _ = writeln!(out, "\nOnly {} orchestrated tasks (< {MIN_TURNS}): too few to conclude anything.", orch.len());
    }
    out.push_str("\nCaveats: ratios are assumed, not billed; the as-Sonnet figure reuses the turn's own tokens; check the quality columns (delegated, ended) before trusting a saving.\n");
    Ok(0)
}

/// A check's prompt as Python's `c.get('prompt', '')` shows it.
fn prompt_of(c: &Row) -> String {
    match c.get("prompt") {
        None => String::new(),
        v => py_str(v),
    }
}

pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let options = match parse(args) {
        Ok(o) => o,
        Err(message) => {
            let help = message.contains("options:");
            if help {
                println!("{message}");
            } else {
                eprintln!("{message}");
            }
            return Ok(if help { 0 } else { 2 });
        }
    };
    let mut out = String::new();
    let code = run(&options, &mut out);
    print!("{out}");
    match code {
        Ok(code) => Ok(code),
        Err(message) => {
            eprintln!("{message}");
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(v: Value) -> Row {
        v.as_object().unwrap().clone()
    }

    fn check(p: f64, trigger: bool, extra: Value) -> Row {
        let mut c = row(json!({"multi_part_p": p, "trigger": trigger, "cutoff": 0.7, "prompt": format!("prompt {p}")}));
        c.extend(extra.as_object().unwrap().clone());
        c
    }

    fn plain(p: f64) -> Row {
        check(p, false, json!({}))
    }

    fn vetoed() -> Row {
        check(0.95, false, json!({"sequential_p": 0.9, "vetoed": true}))
    }

    fn scores(rows: &[Row]) -> Vec<f64> {
        rows.iter().map(|c| score(c).unwrap()).collect()
    }

    #[test]
    fn a_vetoed_check_is_counted_with_its_raw_score() {
        let rows = [plain(0.2), vetoed(), check(0.9, true, json!({"sequential_p": 0.1, "vetoed": false}))];
        let held = vetoes(&rows.iter().collect::<Vec<_>>());
        assert_eq!(held.len(), 1);
        assert_eq!(score(held[0]), Some(0.95));
    }

    #[test]
    fn vetoes_come_highest_raw_score_first() {
        let rows = [check(0.8, false, json!({"vetoed": true})), vetoed()];
        let held: Vec<Row> = vetoes(&rows.iter().collect::<Vec<_>>()).into_iter().cloned().collect();
        assert_eq!(scores(&held), [0.95, 0.8]);
    }

    #[test]
    fn a_sequence_that_never_reached_the_cutoff_was_not_held_back() {
        let low = check(0.1, false, json!({"sequential_p": 0.95, "vetoed": true}));
        assert!(vetoes(&[&low]).is_empty());
        let reached = check(0.7, false, json!({"sequential_p": 0.95, "vetoed": true}));
        assert_eq!(vetoes(&[&reached]).len(), 1);
    }

    #[test]
    fn a_vetoed_prompt_is_not_also_a_near_miss() {
        assert!(near_misses(&[&vetoed()], 0.7).is_empty());
    }

    #[test]
    fn near_misses_use_the_raw_multi_part() {
        let near = check(0.65, false, json!({"sequential_p": 0.1, "vetoed": false}));
        let far = plain(0.4);
        assert_eq!(near_misses(&[&near, &far], 0.7), [&near]);
    }

    #[test]
    fn one_hour_cache_writes_cost_more_than_five_minute_ones() {
        let five = row(json!({"cache_creation_input_tokens": 100}));
        let hour = row(json!({"cache_creation_input_tokens": 100, "cache_creation": {"ephemeral_1h_input_tokens": 100}}));
        let logged = row(json!({"cache_creation_input_tokens": 100, "cache_creation_1h_input_tokens": 40}));
        assert_eq!(tokens_cost(&five), 125.0);
        assert_eq!(tokens_cost(&hour), 200.0);
        assert_eq!(tokens_cost(&logged), 60.0 * 1.25 + 40.0 * 2.0);
    }

    #[test]
    fn old_rows_without_the_new_fields_still_work() {
        let (old_near, old_far, trig) = (plain(0.6), plain(0.1), check(0.9, true, json!({})));
        assert_eq!(near_misses(&[&old_near, &old_far, &trig], 0.7), [&old_near]);
        assert!(vetoes(&[&old_near, &old_far]).is_empty());
        assert!(!is_vetoed(&row(json!({"multi_part_p": null}))));
    }

    #[test]
    fn a_failed_check_with_null_scores_is_neither() {
        let failed = row(json!({"multi_part_p": null, "vetoed": null, "trigger": false}));
        assert!(near_misses(&[&failed], 0.7).is_empty());
        assert!(vetoes(&[&failed]).is_empty());
    }

    #[test]
    fn rows_without_a_number_are_skipped_even_at_a_low_cutoff() {
        let missing = row(json!({"trigger": false, "prompt": "no score"}));
        let null = row(json!({"multi_part_p": null, "trigger": false}));
        let text = row(json!({"multi_part_p": "0.9", "trigger": false}));
        let near = check(0.05, false, json!({"cutoff": 0.1}));
        assert_eq!(near_misses(&[&missing, &null, &text, &near], 0.1), [&near]);
        let without_score = row(json!({"vetoed": true, "cutoff": 0.0}));
        let without_cutoff = check(0.9, false, json!({"vetoed": true, "cutoff": null}));
        let v = vetoed();
        assert_eq!(vetoes(&[&without_score, &without_cutoff, &v]), [&v]);
    }

    fn attempt(extra: Value) -> Row {
        let mut r = row(json!({"kind": "delegate", "provider": "claude", "model": "claude-sonnet-5-5", "ok": true,
            "read_only": false, "wall_ms": 10_000, "landing": "tests_passed"}));
        r.extend(extra.as_object().unwrap().clone());
        r
    }

    #[test]
    fn landings_models_and_failures_are_counted() {
        let rows = [
            attempt(json!({})),
            attempt(json!({"landing": "review_tests_failed", "wall_ms": 30_000})),
            attempt(json!({"provider": "codex", "model": "gpt-6.1-sol", "read_only": true, "landing": "report", "wall_ms": 20_000})),
            attempt(json!({"ok": false, "error_kind": "limit", "landing": null, "wall_ms": null})),
        ];
        let s = worker_summary(&rows);
        assert_eq!((s.attempts, s.ok, s.read_only), (4, 3, 1));
        assert_eq!(s.landings.count(&json!("tests_passed")), 1);
        assert_eq!(s.landings.count(&json!("unknown")), 1, "a row from before landings were logged");
        assert_eq!(s.errors.repr_common(), "{'limit': 1}");
        assert_eq!(s.models.count(&json!("claude:claude-sonnet-5-5")), 3);
        assert_eq!(s.median_wall_s, Some(20.0));
    }

    #[test]
    fn code_usage_cost_prices_cached_input_low_and_output_high() {
        let usage = json!({"input_tokens": 1000, "cached_input_tokens": 800, "output_tokens": 10});
        assert_eq!(code_usage_cost(Some(&usage)), 200.0 + 80.0 + 50.0);
        assert_eq!(code_usage_cost(Some(&Value::Null)), 0.0);
        assert_eq!(code_usage_cost(None), 0.0);
    }

    #[test]
    fn an_attempt_that_failed_without_usage_is_wasted() {
        let usage = json!({"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 0});
        let rows = [
            attempt(json!({"ok": false, "error_kind": "auth", "usage": null})),
            attempt(json!({"ok": false, "error_kind": "quota"})),
            attempt(json!({"ok": false, "error_kind": "other", "usage": usage})),
            attempt(json!({"usage": usage})),
        ];
        let s = worker_summary(&rows);
        assert_eq!(s.wasted, 2, "a failure that used tokens, and a success, are not wasted");
        assert_eq!(s.cost, 200.0);
        let mut out = String::new();
        print_workers(&mut out, &s);
        assert!(out.contains("wasted: 2 of 4 attempts"), "{out}");
    }

    #[test]
    fn the_planner_is_split_from_the_workers_and_from_ordinary_turns() {
        let usage = json!({"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 0});
        let turns = [
            row(json!({"orchestrated": true, "usage": usage})),
            row(json!({"orchestrated": true, "usage": usage})),
            row(json!({"orchestrated": false, "usage": usage})),
            row(json!({"usage": null})),
        ];
        let split = planner_split(&turns);
        assert_eq!((split.turns, split.planner, split.plain_turns, split.plain), (2, 200.0, 2, 100.0));
        let mut out = String::new();
        print_planner_split(&mut out, &split, 200.0);
        assert!(out.contains("planner 200 over 2 turns, workers 200, planner share 50%"), "{out}");
        assert!(out.contains("orchestrated planner 100, ordinary turn 50 (2 turns)"), "{out}");
        let mut none = String::new();
        print_planner_split(&mut none, &planner_split(&[]), 0.0);
        assert!(none.is_empty());
    }

    #[test]
    fn no_rows_and_other_kinds_are_empty() {
        let s = worker_summary(&[row(json!({"kind": "check"})), row(json!({}))]);
        assert_eq!(s.attempts, 0);
        assert_eq!(s.median_wall_s, None);
        let mut out = String::new();
        print_workers(&mut out, &s);
        assert!(out.is_empty(), "prints nothing");
    }

    #[test]
    fn python_formatting_helpers() {
        assert_eq!(comma(1234567.4, 12), "   1,234,567");
        assert_eq!(percent(0.125, 8), "     12%");
        assert_eq!(py_repr(&json!({"a": ["it's", null, true, 1.5]})), "{'a': [\"it's\", None, True, 1.5]}");
    }
}
