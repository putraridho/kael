//! Held-out agreement counts; never print private prompts.
use std::collections::BTreeMap;
use kael_catalog::domain::model_table::TaskType;
use kael_judgment::domain::{classifier::{Model, Thresholds}, local_judge};
use super::data::Row;

pub fn group(task: TaskType) -> &'static str {
    match task {
        TaskType::Security | TaskType::HardDebug | TaskType::Review => "top",
        TaskType::Explain | TaskType::CurrentInfo | TaskType::SimpleEdit => "light",
        _ => "everyday",
    }
}

pub fn report(name: &str, rows: &[Row], model: &Model) {
    println!("{name}: n={}", rows.len());
    for method in ["local_rules", "model_raw", "model_confident", "routing_policy"] {
        let mut matrix = BTreeMap::new();
        let mut security_misses = 0;
        for row in rows {
            let predicted = if method == "local_rules" { Some(local_judge::rules(&row.prompt).task) } else if method == "routing_policy" { Some(local_judge::with_model(&row.prompt, model).task) } else {
                let thresholds = if method == "model_raw" { Thresholds { confidence: 0.0, margin: 0.0 } } else { Thresholds::default() };
                model.predict_with(&row.prompt, thresholds).map(|p| p.task)
            };
            let predicted = if kael_judgment::domain::security::security_level(&row.prompt) == kael_judgment::domain::security::Security::Strong { Some(TaskType::Security) } else { predicted };
            let got = predicted.map_or("abstain", group);
            *matrix.entry((group(row.task), got)).or_insert(0usize) += 1;
            if row.task == TaskType::Security && predicted != Some(TaskType::Security) { security_misses += 1; }
        }
        let agree: usize = matrix.iter().filter(|((a,b),_)| a == b).map(|(_,n)| n).sum();
        let light_predictions: usize = matrix.iter().filter(|((_,b),_)| *b == "light").map(|(_,n)| n).sum();
        let light_correct = matrix.get(&("light", "light")).copied().unwrap_or(0);
        println!("  {method}: route-group agreement {agree}/{}; light precision {light_correct}/{light_predictions}; security misses {security_misses}", rows.len());
        for ((actual, predicted), count) in matrix { println!("    {actual} -> {predicted}: {count}"); }
    }
}

/// Validation only: choose training duration without looking at the test split.
pub fn agreement(rows: &[Row], model: &Model) -> usize {
    rows.iter().filter(|r| model.predict_with(&r.prompt, Thresholds { confidence: 0.0, margin: 0.0 }).is_some_and(|p| group(p.task) == group(r.task))).count()
}
