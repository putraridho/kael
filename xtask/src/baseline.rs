//! `cargo xtask baseline`: run a fixed task set on fixed providers and record what happened.
//!
//! Each task is a tiny self-contained repo with a check (its unit tests, or the facts a read-only
//! answer must name). Every run is one `kael -p --output-format json` turn in a fresh scratch
//! copy, so arms are comparable:
//!
//! ```text
//! completion             % of runs whose check passed
//! interventions          % of runs a person would have had to fix (no answer, or check failed)
//! latency                median and p90 seconds per turn
//! quota interruptions    % of runs that failed over (attempts > 1) or stopped on a limit
//! tokens                 mean input + output tokens per run
//!
//! baseline plan [--arms claude,codex,gemini,auto] [--tasks id,..] [--reps N]
//! baseline run  --out DIR [--arms ...] [--tasks ...] [--reps N] --yes
//! baseline report --out DIR
//! ```
//!
//! `run` spends real quota (one full agentic turn per run); without `--yes` it only prints the plan.
//! It is resumable: runs already in `DIR/runs.jsonl` are skipped. `auto` is the router. The binary is
//! `kael` on PATH, or `KAEL_BIN` (or the older `JEV_CODE_BIN`). The tasks' own checks are Python
//! unittests: they are the fixture the model works on, not tooling.

use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DEFAULT_ARMS: [&str; 4] = ["claude", "codex", "gemini", "auto"];
const TURN_TIMEOUT: Duration = Duration::from_secs(900);
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);
const UNITTEST: [&str; 5] = ["python3", "-I", "-m", "unittest", "-q"];
const LIMIT_WORDS: &str = r"(?i)usage limit|rate limit|quota|limit reached|cooling down";

/// What makes a task pass: its unit tests, or the facts its answer must name.
enum Check {
    Tests { min_tests: usize },
    AnswerHas(&'static [&'static str]),
}

struct Task {
    id: &'static str,
    prompt: &'static str,
    files: &'static [(&'static str, &'static str)],
    check: Check,
}

const TASKS: [Task; 6] = [
    Task {
        id: "bugfix",
        prompt: "test_calc.py fails: add() in calc.py subtracts. Fix add so the tests pass. Change nothing else.",
        files: &[
            ("calc.py", "def add(a, b):\n    return a - b\n\n\ndef mul(a, b):\n    return a * b\n"),
            (
                "test_calc.py",
                "import unittest\nfrom calc import add, mul\n\n\nclass T(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(add(2, 3), 5)\n\n    def test_mul(self):\n        self.assertEqual(mul(2, 3), 6)\n",
            ),
        ],
        check: Check::Tests { min_tests: 1 },
    },
    Task {
        id: "rename",
        prompt: "Rename the function greet to welcome everywhere in this repo (definition and every caller).",
        files: &[
            ("hello.py", "def greet(name):\n    return f\"hi {name}\"\n"),
            ("app.py", "from hello import greet\n\n\ndef main():\n    return greet(\"ana\")\n"),
            (
                "test_app.py",
                "import unittest\nimport hello\nfrom app import main\n\n\nclass T(unittest.TestCase):\n    def test_main(self):\n        self.assertEqual(main(), \"hi ana\")\n\n    def test_renamed(self):\n        self.assertTrue(hasattr(hello, \"welcome\"))\n        self.assertFalse(hasattr(hello, \"greet\"))\n",
            ),
        ],
        check: Check::Tests { min_tests: 1 },
    },
    Task {
        id: "feature",
        prompt: "Add slugify(text) to text_utils.py: lowercase, runs of non-alphanumeric characters become one hyphen, no leading or trailing hyphen. test_text_utils.py describes it; make it pass.",
        files: &[
            ("text_utils.py", "def shout(text):\n    return text.upper()\n"),
            (
                "test_text_utils.py",
                "import unittest\nfrom text_utils import slugify\n\n\nclass T(unittest.TestCase):\n    def test_basic(self):\n        self.assertEqual(slugify(\"Hello, World!\"), \"hello-world\")\n\n    def test_runs(self):\n        self.assertEqual(slugify(\"  a -- b__c  \"), \"a-b-c\")\n\n    def test_digits(self):\n        self.assertEqual(slugify(\"Rust 1.97\"), \"rust-1-97\")\n",
            ),
        ],
        check: Check::Tests { min_tests: 1 },
    },
    Task {
        id: "debug",
        prompt: "Users report that the last page of results is always missing items. test_pages.py reproduces it. Find the cause in pages.py and fix it.",
        files: &[
            (
                "pages.py",
                "def page(items, number, size):\n    start = number * size\n    return items[start:start + size - 1]\n\n\ndef page_count(total, size):\n    return (total + size - 1) // size\n",
            ),
            (
                "test_pages.py",
                "import unittest\nfrom pages import page, page_count\n\n\nclass T(unittest.TestCase):\n    def test_last_page(self):\n        self.assertEqual(page(list(range(10)), 2, 4), [8, 9])\n\n    def test_full_page(self):\n        self.assertEqual(page(list(range(10)), 0, 4), [0, 1, 2, 3])\n\n    def test_count(self):\n        self.assertEqual(page_count(10, 4), 3)\n",
            ),
        ],
        check: Check::Tests { min_tests: 1 },
    },
    Task {
        id: "explain",
        prompt: "Which function in settings.py reads the RETRY_LIMIT setting, and what is its default? Do not change any file.",
        files: &[(
            "settings.py",
            "import os\n\n\ndef load_timeout():\n    return int(os.environ.get(\"TIMEOUT\", \"30\"))\n\n\ndef load_retry_limit():\n    return int(os.environ.get(\"RETRY_LIMIT\", \"7\"))\n",
        )],
        check: Check::AnswerHas(&["load_retry_limit", "7"]),
    },
    Task {
        id: "tests",
        prompt: "Write unit tests for parse_duration in durations.py in a new file test_durations.py (unittest, no new dependencies). Cover seconds, minutes, hours and a bad input.",
        files: &[(
            "durations.py",
            "def parse_duration(text):\n    units = {\"s\": 1, \"m\": 60, \"h\": 3600}\n    if not text or text[-1] not in units or not text[:-1].isdigit():\n        raise ValueError(text)\n    return int(text[:-1]) * units[text[-1]]\n",
        )],
        check: Check::Tests { min_tests: 3 },
    },
];

/// What `plan` and `run` were asked for.
struct PlanArgs {
    arms: String,
    tasks: String,
    reps: i64,
    out: Option<String>,
    yes: bool,
}

/// Keep the names of `pool` that `names` lists, in pool order; an unknown name is an error.
fn selected(names: &str, pool: &[&str], what: &str) -> Result<Vec<String>, String> {
    if names.is_empty() {
        return Ok(pool.iter().map(|s| s.to_string()).collect());
    }
    let wanted: Vec<&str> = names.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
    let unknown: Vec<&str> = wanted.iter().copied().filter(|n| !pool.contains(n)).collect();
    if !unknown.is_empty() {
        return Err(format!("unknown {what}: {} (known: {})", unknown.join(", "), pool.join(", ")));
    }
    Ok(pool.iter().filter(|p| wanted.contains(p)).map(|s| s.to_string()).collect())
}

type Planned = (String, String, i64);

fn plan(args: &PlanArgs) -> Result<Vec<Planned>, String> {
    let mut arms: Vec<String> = args.arms.split(',').map(str::trim).filter(|a| !a.is_empty()).map(str::to_string).collect();
    if arms.is_empty() {
        arms = DEFAULT_ARMS.iter().map(|s| s.to_string()).collect();
    }
    let ids: Vec<&str> = TASKS.iter().map(|t| t.id).collect();
    let tasks = selected(&args.tasks, &ids, "task")?;
    let mut out = Vec::new();
    for arm in &arms {
        for task in &tasks {
            for rep in 0..args.reps {
                out.push((arm.clone(), task.clone(), rep));
            }
        }
    }
    Ok(out)
}

/// A fresh git repo holding the task's files, committed so the diff starts clean.
fn scratch_repo(task: &Task, root: &Path) -> anyhow::Result<()> {
    for (name, body) in task.files {
        std::fs::write(root.join(name), body)?;
    }
    let git = |args: &[&str]| -> anyhow::Result<()> {
        let status = Command::new("git").args(["-c", "user.name=baseline", "-c", "user.email=baseline@localhost"]).args(args).current_dir(root).status()?;
        anyhow::ensure!(status.success(), "git {args:?} failed");
        Ok(())
    };
    git(&["init", "-q"])?;
    git(&["add", "."])?;
    git(&["commit", "-qm", "task"])
}

/// What a command printed and how it ended; `None` when it ran out of time.
pub(crate) struct Finished {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) code: Option<i32>,
}

/// Run `command` in `cwd`, killing it when `timeout` passes. An error is the failure to start it.
pub(crate) fn run_timed(command: &mut Command, cwd: &Path, timeout: Duration) -> std::io::Result<Option<Finished>> {
    let mut child = command.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let drain = |mut pipe: Box<dyn Read + Send>| std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let out = drain(Box::new(child.stdout.take().expect("piped")));
    let err = drain(Box::new(child.stderr.take().expect("piped")));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    Ok(status.map(|s| Finished { stdout, stderr, code: s.code() }))
}

/// One `kael -p` turn: the parsed JSON report (or a failure shell) and the wall seconds.
fn turn(binary: &str, arm: &str, prompt: &str, cwd: &Path) -> (Value, f64) {
    let mut argv: Vec<&str> = vec!["--mode", "edit", "--output-format", "json", "-p", prompt];
    if arm != "auto" {
        argv.splice(0..0, ["-m", arm]);
    }
    let started = Instant::now();
    let report = match run_timed(Command::new(binary).args(&argv), cwd, TURN_TIMEOUT) {
        Ok(None) => json!({"status": "timeout"}),
        Ok(Some(done)) => match done.stdout.lines().rfind(|l| l.trim().starts_with('{')) {
            None => json!({"status": "no_report", "exit_code": done.code}),
            Some(line) => serde_json::from_str(line).unwrap_or_else(|_| json!({"status": "harness_error", "message": "JSONDecodeError"})),
        },
        Err(e) => {
            let name = match e.kind() {
                std::io::ErrorKind::NotFound => "FileNotFoundError",
                std::io::ErrorKind::PermissionDenied => "PermissionError",
                _ => "OSError",
            };
            json!({"status": "harness_error", "message": name})
        }
    };
    (report, started.elapsed().as_secs_f64())
}

fn truthy_str<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Whether the task's check passed, and why not.
fn checked(task: &Task, report: &Value, cwd: &Path) -> (bool, String) {
    match &task.check {
        Check::AnswerHas(words) => {
            let answer = truthy_str(report, "answer").to_lowercase();
            let missing: Vec<&str> = words.iter().copied().filter(|w| !answer.contains(&w.to_lowercase())).collect();
            let changed = Command::new("git").args(["status", "--porcelain"]).current_dir(cwd).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            if !changed.is_empty() {
                return (false, "changed files on a read-only task".into());
            }
            let why = if missing.is_empty() { String::new() } else { format!("answer misses [{}]", missing.iter().map(|m| format!("'{m}'")).collect::<Vec<_>>().join(", ")) };
            (missing.is_empty(), why)
        }
        Check::Tests { min_tests } => {
            let done = match run_timed(Command::new(UNITTEST[0]).args(&UNITTEST[1..]), cwd, CHECK_TIMEOUT) {
                Ok(Some(done)) => done,
                Ok(None) => return (false, "check timed out".into()),
                Err(_) => return (false, "tests failed".into()),
            };
            let ran = Regex::new(r"Ran (\d+) test").expect("a valid pattern").captures(&done.stderr).and_then(|c| c[1].parse::<usize>().ok());
            if done.code != Some(0) {
                return (false, "tests failed".into());
            }
            match ran {
                Some(n) if n < *min_tests => (false, format!("only {n} tests")),
                _ => (true, String::new()),
            }
        }
    }
}

/// One finished run, as `runs.jsonl` records it.
#[derive(Clone, Debug, PartialEq)]
struct RunRow {
    arm: String,
    task: String,
    rep: i64,
    status: Value,
    provider: Value,
    model: Value,
    attempts: i64,
    elapsed_s: f64,
    tokens: i64,
    passed: bool,
    why: String,
    limit_hit: bool,
}

/// `round(x, 2)`: Rust's fixed-precision formatting rounds the exact value half to even, as Python does.
fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

fn int_or_zero(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_f64).unwrap_or(0.0) as i64
}

fn run_one(binary: &str, arm: &str, task: &Task, rep: i64) -> anyhow::Result<RunRow> {
    let tmp = std::env::temp_dir().join(format!("baseline-{}-{}-{}", task.id, std::process::id(), rep));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    scratch_repo(task, &tmp)?;
    let (report, wall) = turn(binary, arm, task.prompt, &tmp);
    let (passed, why) = checked(task, &report, &tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    let usage = report.get("usage").cloned().unwrap_or(Value::Null);
    let message = truthy_str(&report, "message");
    let elapsed_ms = report.get("elapsed_ms").and_then(Value::as_f64).filter(|v| *v != 0.0).unwrap_or(wall * 1000.0);
    Ok(RunRow {
        arm: arm.to_string(),
        task: task.id.to_string(),
        rep,
        status: report.get("status").cloned().unwrap_or(Value::Null),
        provider: report.get("provider").cloned().unwrap_or(Value::Null),
        model: report.get("model").cloned().unwrap_or(Value::Null),
        attempts: int_or_zero(report.get("attempts")),
        elapsed_s: round2(elapsed_ms / 1000.0),
        tokens: int_or_zero(usage.get("input_tokens")) + int_or_zero(usage.get("output_tokens")),
        passed,
        why,
        limit_hit: Regex::new(LIMIT_WORDS).expect("a valid pattern").is_match(message),
    })
}

/// A string as Python's `json.dumps` writes it (non-ASCII escaped).
fn py_json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (' '..='~').contains(&c) => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{u:04x}");
                }
            }
        }
    }
    out.push('"');
    out
}

fn py_json(v: &Value) -> String {
    match v {
        Value::String(s) => py_json_str(s),
        other => other.to_string(),
    }
}

impl RunRow {
    /// The row as Python's `json.dumps(row)` writes it: keys in this order, `", "` and `": "` separators.
    fn to_line(&self) -> String {
        let fields = [
            ("arm", py_json_str(&self.arm)),
            ("task", py_json_str(&self.task)),
            ("rep", self.rep.to_string()),
            ("status", py_json(&self.status)),
            ("provider", py_json(&self.provider)),
            ("model", py_json(&self.model)),
            ("attempts", self.attempts.to_string()),
            ("elapsed_s", format!("{:?}", self.elapsed_s)),
            ("tokens", self.tokens.to_string()),
            ("passed", self.passed.to_string()),
            ("why", py_json_str(&self.why)),
            ("limit_hit", self.limit_hit.to_string()),
        ];
        format!("{{{}}}", fields.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect::<Vec<_>>().join(", "))
    }

    fn from_value(v: &Value) -> Option<RunRow> {
        Some(RunRow {
            arm: v.get("arm")?.as_str()?.to_string(),
            task: v.get("task")?.as_str()?.to_string(),
            rep: v.get("rep")?.as_i64()?,
            status: v.get("status").cloned().unwrap_or(Value::Null),
            provider: v.get("provider").cloned().unwrap_or(Value::Null),
            model: v.get("model").cloned().unwrap_or(Value::Null),
            attempts: int_or_zero(v.get("attempts")),
            elapsed_s: v.get("elapsed_s")?.as_f64()?,
            tokens: int_or_zero(v.get("tokens")),
            passed: v.get("passed")?.as_bool()?,
            why: truthy_str(v, "why").to_string(),
            limit_hit: v.get("limit_hit").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

fn load_runs(out: &Path) -> Vec<RunRow> {
    let Ok(text) = std::fs::read_to_string(out.join("runs.jsonl")) else { return Vec::new() };
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| RunRow::from_value(&v)).collect()
}

/// Run what `args` plans, minus what `out` already holds, printing to `stdout` and progress to `stderr`.
fn run(args: &PlanArgs, binary: &str, stdout: &mut dyn Write, stderr: &mut dyn Write) -> Result<i32, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut todo = plan(args)?;
    let out = PathBuf::from(args.out.as_deref().unwrap_or_default());
    let done: HashSet<(String, String, i64)> = load_runs(&out).into_iter().map(|r| (r.arm, r.task, r.rep)).collect();
    let recorded = done.len();
    todo.retain(|t| !done.contains(t));
    writeln!(stdout, "{} turns to run ({recorded} already recorded); each spends real quota.", todo.len()).map_err(io)?;
    if !args.yes {
        writeln!(stdout, "dry run: add --yes to spend it").map_err(io)?;
        return Ok(0);
    }
    std::fs::create_dir_all(&out).map_err(io)?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(out.join("runs.jsonl")).map_err(io)?;
    for (arm, task_id, rep) in todo {
        let task = TASKS.iter().find(|t| t.id == task_id).expect("planned from the known tasks");
        let row = run_one(binary, &arm, task, rep).map_err(|e| e.to_string())?;
        writeln!(file, "{}", row.to_line()).map_err(io)?;
        file.flush().map_err(io)?;
        let mark = if row.passed { "pass".to_string() } else { format!("FAIL ({})", if row.why.is_empty() { status_text(&row.status) } else { row.why.clone() }) };
        writeln!(stderr, "{arm:8} {task_id:8} #{rep}  {mark}  {:?}s  {}", row.elapsed_s, status_text(&row.model)).map_err(io)?;
    }
    Ok(0)
}

/// Python's `str` of a JSON scalar.
fn status_text(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The metrics of one arm.
#[derive(Debug, PartialEq)]
struct ArmSummary {
    runs: usize,
    completion: f64,
    interventions: f64,
    median_s: f64,
    p90_s: f64,
    quota_interruptions: f64,
    tokens: f64,
}

/// `statistics.median`.
fn median(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    }
}

/// Per-arm metrics, in first-seen arm order.
fn summary(rows: &[RunRow]) -> Vec<(String, ArmSummary)> {
    let mut arms: Vec<(String, Vec<&RunRow>)> = Vec::new();
    for r in rows {
        match arms.iter_mut().find(|(a, _)| *a == r.arm) {
            Some((_, rs)) => rs.push(r),
            None => arms.push((r.arm.clone(), vec![r])),
        }
    }
    arms.into_iter()
        .map(|(arm, rs)| {
            let n = rs.len();
            let share = |f: &dyn Fn(&RunRow) -> bool| rs.iter().filter(|r| f(r)).count() as f64 / n as f64;
            let mut times: Vec<f64> = rs.iter().map(|r| r.elapsed_s).collect();
            times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let summary = ArmSummary {
                runs: n,
                completion: share(&|r| r.passed),
                interventions: share(&|r| r.status.as_str() != Some("answered") || !r.passed),
                median_s: median(&times),
                p90_s: times[(n - 1).min((0.9 * n as f64) as usize)],
                quota_interruptions: share(&|r| r.attempts > 1 || r.limit_hit),
                tokens: rs.iter().map(|r| r.tokens).sum::<i64>() as f64 / n as f64,
            };
            (arm, summary)
        })
        .collect()
}

fn report(out: &str, stdout: &mut dyn Write) -> Result<i32, String> {
    let rows = load_runs(Path::new(out));
    if rows.is_empty() {
        return Err(format!("no runs in {out}/runs.jsonl"));
    }
    let io = |e: std::io::Error| e.to_string();
    writeln!(stdout, "| arm | runs | completion | interventions | median s | p90 s | quota interruptions | tokens/run |").map_err(io)?;
    writeln!(stdout, "|---|---|---|---|---|---|---|---|").map_err(io)?;
    for (arm, m) in summary(&rows) {
        writeln!(
            stdout,
            "| {arm} | {} | {:.0}% | {:.0}% | {:.0} | {:.0} | {:.0}% | {:.0} |",
            m.runs,
            m.completion * 100.0,
            m.interventions * 100.0,
            m.median_s,
            m.p90_s,
            m.quota_interruptions * 100.0,
            m.tokens
        )
        .map_err(io)?;
    }
    Ok(0)
}

const USAGE: &str = "usage: baseline [-h] {plan,run,report} ...";

/// argparse's behaviour for the sub-commands' options (`--opt value` or `--opt=value`).
fn parse(args: &[String]) -> Result<(String, PlanArgs), String> {
    let fail = |m: String| format!("{USAGE}\nbaseline: error: {m}");
    let Some(cmd) = args.first().cloned() else { return Err(fail("the following arguments are required: cmd".into())) };
    if !["plan", "run", "report"].contains(&cmd.as_str()) {
        return Err(fail(format!("argument cmd: invalid choice: '{cmd}' (choose from 'plan', 'run', 'report')")));
    }
    let mut p = PlanArgs { arms: String::new(), tasks: String::new(), reps: 1, out: None, yes: false };
    let mut i = 1;
    while i < args.len() {
        let (name, inline) = match args[i].split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (args[i].clone(), None),
        };
        i += 1;
        let known: &[&str] = match cmd.as_str() {
            "plan" => &["--arms", "--tasks", "--reps"],
            "run" => &["--arms", "--tasks", "--reps", "--out", "--yes"],
            _ => &["--out"],
        };
        let candidates: Vec<&str> = known.iter().copied().filter(|k| name.len() > 2 && k.starts_with(name.as_str())).collect();
        let flag = match candidates[..] {
            [f] => f,
            _ => return Err(fail(format!("unrecognized arguments: {}", args[i - 1]))),
        };
        if flag == "--yes" {
            p.yes = true;
            continue;
        }
        let value = match inline {
            Some(v) => v,
            None => {
                i += 1;
                args.get(i - 1).cloned().ok_or_else(|| fail(format!("argument {flag}: expected one argument")))?
            }
        };
        match flag {
            "--arms" => p.arms = value,
            "--tasks" => p.tasks = value,
            "--reps" => p.reps = value.parse().map_err(|_| fail(format!("argument --reps: invalid int value: '{value}'")))?,
            _ => p.out = Some(value),
        }
    }
    if cmd != "plan" && p.out.is_none() {
        return Err(fail("the following arguments are required: --out".into()));
    }
    Ok((cmd, p))
}

pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let (cmd, parsed) = match parse(args) {
        Ok(p) => p,
        Err(message) => {
            eprintln!("{message}");
            return Ok(2);
        }
    };
    let binary = crate::util::kael_binary();
    let result = match cmd.as_str() {
        "plan" => plan(&parsed).map(|todo| {
            println!("{} turns: {}", todo.len(), todo.iter().map(|(a, t, r)| format!("{a}/{t}#{r}")).collect::<Vec<_>>().join(", "));
            0
        }),
        "run" => run(&parsed, &binary, &mut std::io::stdout(), &mut std::io::stderr()),
        _ => report(parsed.out.as_deref().unwrap_or_default(), &mut std::io::stdout()),
    };
    Ok(result.unwrap_or_else(|message| {
        eprintln!("{message}");
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A fake kael: the `good` arm fixes `calc.py` and answers the explain task; any other arm fails on a limit.
    const FAKE: &str = r#"#!/bin/sh
arm=auto
prompt=""
while [ $# -gt 0 ]; do
  case "$1" in
    -m) arm="$2"; shift ;;
    -p) prompt="$2"; shift ;;
  esac
  shift
done
if [ "$arm" = good ]; then
  case "$prompt" in *"add()"*) sed 's/a - b/a + b/' calc.py > calc.py.tmp && mv calc.py.tmp calc.py ;; esac
  answer=""
  case "$prompt" in *RETRY_LIMIT*) answer="load_retry_limit, default 7" ;; esac
  printf '{"status": "answered", "exit_code": 0, "answer": "%s", "message": "", "provider": "good", "model": "good-model", "attempts": 1, "elapsed_ms": 1500, "usage": {"input_tokens": 10, "output_tokens": 5}}\n' "$answer"
else
  printf '{"status": "failed", "exit_code": 1, "answer": "", "message": "claude hit its usage limit", "provider": "%s", "model": "%s-model", "attempts": 2, "elapsed_ms": 1500, "usage": {"input_tokens": 10, "output_tokens": 5}}\n' "$arm" "$arm"
fi
"#;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-baseline-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(out: &Path, yes: bool) -> PlanArgs {
        PlanArgs { arms: "good,bad".into(), tasks: "bugfix,explain".into(), reps: 1, out: Some(out.display().to_string()), yes }
    }

    fn run_text(a: &PlanArgs, fake: &str) -> String {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(a, fake, &mut out, &mut err).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_fake_jev_code_is_driven_and_resumed() {
        let tmp = scratch("fake");
        let fake = tmp.join("fake-kael");
        std::fs::write(&fake, FAKE).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fake = fake.display().to_string();
        let out = tmp.join("out");

        let dry = run_text(&args(&out, false), &fake);
        assert!(dry.contains("4 turns to run") && dry.contains("dry run"), "{dry}");
        assert!(!out.exists(), "a dry run writes nothing");

        run_text(&args(&out, true), &fake);
        let rows = load_runs(&out);
        assert_eq!(rows.len(), 4, "{rows:?}");
        assert!(rows.iter().filter(|r| r.arm == "good").all(|r| r.passed), "{rows:?}");

        let again = run_text(&args(&out, true), &fake);
        assert!(again.contains("0 turns to run (4 already recorded)"), "{again}");

        let table = summary(&rows);
        let (good, bad) = (&table[0].1, &table[1].1);
        assert!(good.completion == 1.0 && good.interventions == 0.0, "{table:?}");
        assert!(good.quota_interruptions == 0.0 && good.median_s == 1.5, "{table:?}");
        assert!(bad.completion == 0.0 && bad.interventions == 1.0, "{table:?}");
        assert_eq!(bad.quota_interruptions, 1.0);

        let mut rep = Vec::new();
        report(&out.display().to_string(), &mut rep).unwrap();
        let rep = String::from_utf8(rep).unwrap();
        assert!(rep.contains("| good | 2 | 100% | 0% |"), "{rep}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn no_task_passes_before_any_change() {
        for task in &TASKS {
            let tmp = scratch(task.id);
            scratch_repo(task, &tmp).unwrap();
            let (ok, _) = checked(task, &json!({"answer": ""}), &tmp);
            std::fs::remove_dir_all(&tmp).ok();
            assert!(!ok, "{} passes before any change", task.id);
        }
    }

    #[test]
    fn a_read_only_task_fails_when_files_changed() {
        let explain = TASKS.iter().find(|t| t.id == "explain").unwrap();
        let tmp = scratch("readonly");
        scratch_repo(explain, &tmp).unwrap();
        std::fs::write(tmp.join("settings.py"), "x = 1\n").unwrap();
        let (ok, why) = checked(explain, &json!({"answer": "load_retry_limit, 7"}), &tmp);
        std::fs::remove_dir_all(&tmp).ok();
        assert!(!ok && why.contains("read-only"), "{why}");
    }

    #[test]
    fn rows_are_written_as_python_writes_them() {
        let row = RunRow {
            arm: "a".into(),
            task: "t".into(),
            rep: 0,
            status: json!("answered"),
            provider: Value::Null,
            model: json!("m\u{e9}"),
            attempts: 1,
            elapsed_s: 2.0,
            tokens: 15,
            passed: true,
            why: String::new(),
            limit_hit: false,
        };
        assert_eq!(
            row.to_line(),
            r#"{"arm": "a", "task": "t", "rep": 0, "status": "answered", "provider": null, "model": "m\u00e9", "attempts": 1, "elapsed_s": 2.0, "tokens": 15, "passed": true, "why": "", "limit_hit": false}"#
        );
        assert_eq!(RunRow::from_value(&serde_json::from_str(&row.to_line()).unwrap()), Some(row));
        assert_eq!(round2(1.005), 1.0);
        assert_eq!(round2(2.675), 2.67);
    }
}
