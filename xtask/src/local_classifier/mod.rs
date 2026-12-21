//! Offline training and held-out evaluation of the local classifier.
mod data;
mod report;
mod security;

use anyhow::{bail, Result};
use kael_judgment::domain::classifier::Model;

pub fn main(args: &[String]) -> Result<i32> {
    if let [mode, root, output] = args {
        if mode == "security-report" { return security::report(std::path::Path::new(root), std::path::Path::new(output)); }
    }
    if args.len() != 2 { bail!("usage: cargo xtask local-classifier <data-dir> <output-weights>"); }
    let rows = data::load(std::path::Path::new(&args[0]))?;
    let (train, validation, test, conflicts, duplicates) = data::split(rows);
    println!("rows: train={} validation={} test={} conflict-excluded={} duplicates-excluded={}", train.len(), validation.len(), test.len(), conflicts, duplicates);
    if train.is_empty() || validation.is_empty() || test.is_empty() { bail!("all three splits must contain data"); }
    let mut model = Model::default();
    let mut best = (0, model.clone(), 0);
    for epoch in 1..=100 {
        for row in &train { model.train_one(&row.prompt, row.task, 0.1); }
        if [10, 30, 60, 100].contains(&epoch) {
            let agreement = report::agreement(&validation, &model);
            println!("validation raw agreement after {epoch} epochs: {agreement}/{}", validation.len());
            if agreement > best.0 { best = (agreement, model.clone(), epoch); }
        }
    }
    let (_, model, epoch) = best;
    println!("selected {epoch} epochs by validation agreement");
    println!("Scores and thresholds are uncalibrated; abstentions count against agreement. Validate before use.");
    report::report("validation", &validation, &model);
    report::report("test", &test, &model);
    std::fs::write(&args[1], model.to_bytes())?;
    Ok(0)
}
