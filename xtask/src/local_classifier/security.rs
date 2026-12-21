//! Re-evaluate the saved answer grades for security-related prompts without model calls.

use std::collections::BTreeMap;
use std::path::Path;
use anyhow::{bail, Result};
use kael_judgment::domain::security::{security_level, Security};
use crate::provider_eval::data::load_graded_items;

pub fn report(root: &Path, output: &Path) -> Result<i32> {
    let items = load_graded_items(root);
    if items.is_empty() { bail!("no saved answer grades found"); }
    let mut counts: BTreeMap<&str, [usize; 5]> = BTreeMap::new();
    for item in items {
        let strong = security_level(&item.prompt) == Security::Strong;
        let group = match (item.category.as_str() == "security", strong) {
            (true, true) => "Security category, strong keyword",
            (true, false) => "Security category, no strong keyword",
            (false, true) => "Other category, strong keyword",
            (false, false) => continue,
        };
        let row = counts.entry(group).or_default();
        row[0] += 1;
        match item.sonnet_verdict.as_str() { "correct" => row[1] += 1, "partial" => row[2] += 1, "wrong" => row[3] += 1, _ => {} }
        row[4] += usize::from(item.miss && item.opus_verdict.as_deref() == Some("correct"));
    }
    let mut text = String::from("# Security routing evaluation\n\nRe-evaluated from the saved Lunagraph Sonnet answers and original Opus grades. No new answer generation or grading calls were made. These historical model grades are not independent human judgments or a test of Sonnet at high effort. Categories describe prompts, not an authority to remove the security override.\n\n| Set | Graded | Sonnet correct | Partial | Wrong | Miss corrected by Opus |\n|---|---:|---:|---:|---:|---:|\n");
    for (group, n) in counts { text.push_str(&format!("| {group} | {} | {} | {} | {} | {} |\n", n[0], n[1], n[2], n[3], n[4])); }
    text.push_str("\nThe strong-keyword guard stays enabled. A non-security category with a strong keyword is a candidate false positive, not proof that a lower model is safe. Relaxing the guard requires a separate graded comparison that includes security misses and adversarial or misleading wording.\n");
    std::fs::write(output, &text)?;
    print!("{text}");
    Ok(0)
}
