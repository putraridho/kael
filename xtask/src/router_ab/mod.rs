//! `cargo xtask router-ab`: does the router beat a pinned model on real work? An objective A/B test.
//!
//! Each task is a past commit of this repository. A run starts from a history-free snapshot of the
//! commit's parent (so the agent cannot read the answer from git), gives the agent a description of
//! the change, and lets one `jev-code -p` turn do it (a task with follow-ups sends them as more
//! turns of the same conversation, with `-c`). Then the commit's own tests, which the agent never
//! saw, are put back and run. Pass or fail is decided by those tests alone: no model grades.
//!
//! ```text
//! router-ab validate [--only id,..]              no model calls: each task's hidden tests must fail
//!                                                on its starting point and pass on the real commit
//! router-ab run --out DIR [--arms sonnet,opus,auto] [--only id,..] [--reps N] --yes
//! router-ab report --out DIR [--baseline ARM]
//! ```
//!
//! `run` spends real quota: one full agentic turn per message, task, arm and repetition. Without `--yes` it
//! prints the plan. It is resumable (runs in `DIR/runs.jsonl` are skipped) and goes task by task,
//! every arm on a task before the next, so a quota stop hurts all arms alike. An arm is a `-m`
//! target (`sonnet`, `opus`, `codex`, `claude:claude-sonnet-5-5`) or `auto`, the router. Each run's
//! diff is kept in `DIR/diffs`. The tasks are `eval/router-ab/tasks.json`; the binary is `jev-code`
//! on PATH, or `JEV_CODE_BIN`.
//!
//! The default arms are Sonnet, Opus and the router: whether the router passes as often as Sonnet,
//! and whether it costs less than always taking the strongest model. Tokens count every attempt
//! of every turn, failed ones included, and the report prices them at list API prices, because
//! providers count tokens differently. One-shot runs do not orchestrate, so orchestration's cost
//! is measured by `cargo xtask orch-report`, not here. Costs vary a lot between runs of the same
//! task: quote figures from `--reps 3` or more.

mod check;
mod cost;
mod report;
mod row;
mod stats;
mod task;
mod turn;
mod workspace;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use row::Row;
use task::Task;

const TASKS_FILE: &str = "eval/router-ab/tasks.json";
const DEFAULT_ARMS: &str = "sonnet,opus,auto";

/// The parsed command line.
#[derive(Debug, Default)]
struct Args {
    command: String,
    out: Option<PathBuf>,
    arms: Vec<String>,
    only: Vec<String>,
    reps: u32,
    yes: bool,
    baseline: Option<String>,
}

fn list(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

fn parse(args: &[String]) -> anyhow::Result<Args> {
    let mut parsed = Args { command: args.first().cloned().unwrap_or_default(), arms: list(DEFAULT_ARMS), reps: 1, ..Args::default() };
    let mut rest = args.iter().skip(1);
    while let Some(flag) = rest.next() {
        let mut value = || rest.next().cloned().ok_or_else(|| anyhow::anyhow!("{flag} needs a value"));
        match flag.as_str() {
            "--out" => parsed.out = Some(PathBuf::from(value()?)),
            "--arms" => parsed.arms = list(&value()?),
            "--only" => parsed.only = list(&value()?),
            "--reps" => parsed.reps = value()?.parse()?,
            "--baseline" => parsed.baseline = Some(value()?),
            "--yes" => parsed.yes = true,
            other => anyhow::bail!("unknown flag {other}"),
        }
    }
    Ok(parsed)
}

pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let args = parse(args)?;
    let repo = workspace::repo_root()?;
    let tasks = task::load(&repo.join(TASKS_FILE), &args.only)?;
    match args.command.as_str() {
        "validate" => validate(&repo, &tasks),
        "run" => run(&repo, &tasks, &args),
        "report" => {
            let out = args.out.as_deref().ok_or_else(|| anyhow::anyhow!("report needs --out DIR"))?;
            print!("{}", report::render(&row::load(out), args.baseline.as_deref()));
            Ok(0)
        }
        _ => {
            eprintln!("usage: cargo xtask router-ab validate|run|report (see xtask/src/router_ab/mod.rs)");
            Ok(2)
        }
    }
}

/// Check every task's harness without a model: the hidden tests fail before and pass after.
fn validate(repo: &Path, tasks: &[Task]) -> anyhow::Result<i32> {
    let scratch = std::env::temp_dir().join(format!("router-ab-validate-{}", std::process::id()));
    let target = scratch.join("target");
    let dir = scratch.join("work");
    let mut broken = 0;
    for task in tasks {
        workspace::snapshot(repo, &format!("{}^", task.commit), &dir)?;
        workspace::overlay(repo, &task.commit, &task.hidden, &dir)?;
        let failed_before = !check::run(&task.checks, &dir, &target).passed;
        workspace::snapshot(repo, &task.commit, &dir)?;
        let verdict = check::run(&task.checks, &dir, &target);
        let ok = failed_before && verdict.passed;
        broken += usize::from(!ok);
        println!("{:28} before: {:6} after: {:6} {}", task.id, if failed_before { "fails" } else { "PASSES" }, if verdict.passed { "passes" } else { "FAILS" }, if ok { "ok" } else { verdict.why.as_str() });
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(i32::from(broken > 0))
}

/// The runs `args` asks for, task-major, minus those `done` already holds.
fn plan(tasks: &[Task], args: &Args, done: &HashSet<(String, String, u32)>) -> Vec<(usize, String, u32)> {
    let mut todo = Vec::new();
    for rep in 1..=args.reps {
        for (i, task) in tasks.iter().enumerate() {
            for arm in &args.arms {
                if !done.contains(&(arm.clone(), task.id.clone(), rep)) {
                    todo.push((i, arm.clone(), rep));
                }
            }
        }
    }
    todo
}

fn run(repo: &Path, tasks: &[Task], args: &Args) -> anyhow::Result<i32> {
    let out = args.out.as_deref().ok_or_else(|| anyhow::anyhow!("run needs --out DIR"))?;
    let done: HashSet<_> = row::load(out).into_iter().map(|r| (r.arm, r.task, r.rep)).collect();
    let todo = plan(tasks, args, &done);
    let turns: usize = todo.iter().map(|(i, _, _)| tasks[*i].messages().count()).sum();
    println!("{} runs, {turns} turns, to do ({} runs already recorded); each turn spends real quota.", todo.len(), done.len());
    if !args.yes {
        println!("dry run: add --yes to spend it");
        return Ok(0);
    }
    std::fs::create_dir_all(out.join("diffs"))?;
    let binary = std::env::var("JEV_CODE_BIN").unwrap_or_else(|_| "jev-code".into());
    for (i, arm, rep) in todo {
        let row = run_one(repo, out, &binary, &tasks[i], &arm, rep)?;
        row::append(out, &row)?;
        let mark = if row.passed { "pass".to_string() } else { format!("FAIL ({})", row.why) };
        eprintln!("{arm:10} {:28} #{rep} {mark}  {:.0}s  {}", row.task, row.elapsed_s, row.model.as_deref().unwrap_or("-"));
        std::io::stderr().flush()?;
    }
    Ok(0)
}

fn run_one(repo: &Path, out: &Path, binary: &str, task: &Task, arm: &str, rep: u32) -> anyhow::Result<Row> {
    let dir = out.join("work");
    workspace::snapshot(repo, &format!("{}^", task.commit), &dir)?;
    let target = out.join("target");
    let mut turns = Vec::new();
    for (i, message) in task.messages().enumerate() {
        let turn = turn::run(binary, arm, message, &dir, &target, i > 0);
        let answered = turn.report.status == "answered";
        turns.push(turn);
        if !answered {
            break;
        }
    }
    let diff = workspace::diff(&dir)?;
    let name = format!("{arm}-{}-{rep}", task.id).replace([':', '/'], "_");
    std::fs::write(out.join("diffs").join(format!("{name}.patch")), &diff)?;
    let log: String = turns.iter().map(|t| format!("{}\n{}\n", t.progress, t.report.message)).collect();
    std::fs::write(out.join("diffs").join(format!("{name}.log")), log)?;
    workspace::overlay(repo, &task.commit, &task.hidden, &dir)?;
    let verdict = check::run(&task.checks, &dir, &target);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(Row::new(arm, task, rep, &turns, verdict, !diff.is_empty()))
}
