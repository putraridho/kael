//! How often is Jev right about how wide a team should work and how risky the work is?
//!
//! `cargo xtask team-accuracy` asks Jev about every job in `eval/team/jobs.jsonl` (it needs
//! `JEV_API_KEY`, and sends one request a job) and holds its two answers against the labels:
//! `swarm`, many small alike pieces, and `risky`, where a mistake would be costly.
//! `cargo xtask team-accuracy <out.jsonl>` scores answers saved before, asking nothing.
//!
//! It prints, for each question at the threshold Kael uses, how many jobs were judged right, the
//! wrong yeses and the wrong noes with their prompts, and what other thresholds would have given.
//! The labels are one person's judgment, so a miss is a reason to read the prompt, not proof that
//! Jev is wrong.

use std::collections::HashMap;

use anyhow::{bail, Context, Result};
use kael_judgment::domain::thresholds::{GRILL_RISK_P, SWARM_P};
use serde_json::Value;

const JOBS: &str = "eval/team/jobs.jsonl";
const CUTS: [f64; 6] = [0.5, 0.6, 0.7, 0.8, 0.9, 0.95];

/// One question's answers: the label, Jev's probability and the prompt of each answered job.
type Answers = Vec<(bool, f64, String)>;

/// How a question did at one threshold.
#[derive(Debug, Default, PartialEq, Eq)]
struct Score {
    right: usize,
    wrong_yes: Vec<String>,
    wrong_no: Vec<String>,
}

fn score(answers: &Answers, cut: f64) -> Score {
    let mut out = Score::default();
    for (label, p, prompt) in answers {
        match (label, *p >= cut) {
            (true, false) => out.wrong_no.push(format!("{p:.2}  {prompt}")),
            (false, true) => out.wrong_yes.push(format!("{p:.2}  {prompt}")),
            _ => out.right += 1,
        }
    }
    out
}

fn rows(text: &str) -> Vec<Value> {
    text.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The answers to `answer` (`swarm_p`), beside the label `label` of the same job. Jobs that got no
/// answer are left out; the caller counts them.
fn matched(jobs: &[Value], given: &[Value], label: &str, answer: &str) -> Answers {
    let id = |v: &Value| v["id"].as_str().map(String::from);
    let by_id: HashMap<String, &Value> = given.iter().filter_map(|row| Some((id(row)?, row))).collect();
    jobs.iter()
        .filter_map(|job| Some((job[label].as_bool()?, by_id.get(&id(job)?)?[answer].as_f64()?, job["prompt"].as_str()?.to_string())))
        .collect()
}

fn report(name: &str, answers: &Answers, jobs: usize, cut: f64) -> String {
    let s = score(answers, cut);
    let share = if answers.is_empty() { 0.0 } else { 100.0 * s.right as f64 / answers.len() as f64 };
    let mut out = format!("\n{name}: right on {} of {} ({share:.0}%) at {cut:.2}", s.right, answers.len());
    if answers.len() < jobs {
        out.push_str(&format!(", {} jobs got no answer", jobs - answers.len()));
    }
    for (what, prompts) in [("said yes, labelled no", &s.wrong_yes), ("said no, labelled yes", &s.wrong_no)] {
        out.push_str(&format!("\n  {what}: {}", prompts.len()));
        out.extend(prompts.iter().map(|p| format!("\n    {p}")));
    }
    out.push_str("\n  other thresholds:");
    for cut in CUTS {
        let s = score(answers, cut);
        out.push_str(&format!("\n    {cut:.2}  right {:>3}  wrong yes {:>3}  wrong no {:>3}", s.right, s.wrong_yes.len(), s.wrong_no.len()));
    }
    out
}

/// Ask Jev about every job through the `route` program, as Kael asks it.
fn ask() -> Result<String> {
    let out = std::process::Command::new("cargo")
        .args(["run", "--quiet", "--bin", "route", JOBS])
        .current_dir(crate::util::root())
        .envs([("ROUTE_MODE", "provider"), ("ROUTE_JSON", "1")])
        .stderr(std::process::Stdio::inherit())
        .output()
        .context("could not start the route program")?;
    if !out.status.success() {
        bail!("asking Jev failed: does JEV_API_KEY hold a key that works?");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `cargo xtask team-accuracy [<out.jsonl>]`: see the module documentation.
pub fn main(args: &[String]) -> Result<i32> {
    let jobs = rows(&std::fs::read_to_string(crate::util::root().join(JOBS)).with_context(|| format!("read {JOBS}"))?);
    let given = match args {
        [] => ask()?,
        [path] => std::fs::read_to_string(path).with_context(|| format!("read {path}"))?,
        _ => bail!("usage: cargo xtask team-accuracy [<out.jsonl>]"),
    };
    let given = rows(&given);
    let (swarm, risky) = (matched(&jobs, &given, "swarm", "swarm_p"), matched(&jobs, &given, "risky", "risky_p"));
    println!("{} labelled jobs", jobs.len());
    println!("{}", report("swarm (many small alike pieces)", &swarm, jobs.len(), SWARM_P));
    println!("{}", report("risky (a mistake would be costly)", &risky, jobs.len(), GRILL_RISK_P));
    Ok(i32::from(swarm.is_empty() && risky.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_held_against_the_labels_of_the_same_job() {
        let jobs = [json!({"id": "a", "prompt": "port 14 handlers", "swarm": true}), json!({"id": "b", "prompt": "fix a typo", "swarm": false}), json!({"id": "c", "prompt": "no answer", "swarm": true})];
        let given = [json!({"id": "b", "swarm_p": 0.95}), json!({"id": "a", "swarm_p": 0.92}), json!({"id": "c", "failed": true})];
        let answers = matched(&jobs, &given, "swarm", "swarm_p");
        assert_eq!(answers.len(), 2, "a job without an answer is not scored");
        assert_eq!(score(&answers, 0.9), Score { right: 1, wrong_yes: vec!["0.95  fix a typo".into()], wrong_no: vec![] });
        assert_eq!(score(&answers, 0.94).wrong_no, ["0.92  port 14 handlers"]);
        assert!(report("swarm", &answers, 3, 0.9).contains("right on 1 of 2 (50%) at 0.90, 1 jobs got no answer"));
    }

    #[test]
    fn every_shipped_job_is_labelled_and_both_labels_have_both_answers() {
        let text = std::fs::read_to_string(crate::util::root().join(JOBS)).unwrap();
        let jobs = rows(&text);
        assert_eq!(jobs.len(), text.lines().filter(|l| !l.trim().is_empty()).count(), "each line reads");
        let ids: std::collections::HashSet<&str> = jobs.iter().filter_map(|j| j["id"].as_str()).collect();
        assert_eq!(ids.len(), jobs.len(), "each has an id of its own");
        for label in ["swarm", "risky"] {
            let yes = jobs.iter().filter(|j| j[label].as_bool().unwrap()).count();
            assert!(yes >= 10 && jobs.len() - yes >= 10, "{label}: {yes} of {}", jobs.len());
        }
    }
}
