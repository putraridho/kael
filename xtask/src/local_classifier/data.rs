//! Loading, deduplication and leakage-safe grouped splits.
use std::collections::BTreeMap;
use std::path::Path;
use anyhow::{bail, Context, Result};
use kael_catalog::domain::model_table::TaskType;
use kael_judgment::domain::classifier::stable_hash;

#[derive(Clone, Debug)]
pub struct Row { pub id: String, pub prompt: String, pub task: TaskType }

fn normalize(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() }

pub fn load(dir: &Path) -> Result<Vec<Row>> {
    let mut paths = std::fs::read_dir(dir)?.map(|e| e.map(|e| e.path())).collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    let mut rows = Vec::new();
    for path in paths.into_iter().filter(|p| p.extension().is_some_and(|e| e == "jsonl")) {
        let contents = std::fs::read_to_string(&path)?;
        for (line, text) in contents.lines().enumerate() {
            if text.trim().is_empty() { continue; }
            let value: serde_json::Value = serde_json::from_str(text).with_context(|| format!("{}:{}: invalid JSON", path.display(), line + 1))?;
            let field = |name: &str| value.get(name).and_then(|v| v.as_str()).filter(|v| !v.trim().is_empty()).with_context(|| format!("{}:{}: missing {name}", path.display(), line + 1));
            let task = field("task")?.parse().map_err(|_| anyhow::anyhow!("{}:{}: invalid task", path.display(), line + 1))?;
            rows.push(Row { id: field("id")?.to_owned(), prompt: field("prompt")?.to_owned(), task });
        }
    }
    if rows.is_empty() { bail!("no rows in JSONL files"); }
    Ok(rows)
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i { parent[i] = parent[parent[i]]; i = parent[i]; }
    i
}

/// Connected IDs and normalized prompts form one group, including transitive duplicates.
pub fn split(rows: Vec<Row>) -> (Vec<Row>, Vec<Row>, Vec<Row>, usize, usize) {
    let mut parent: Vec<usize> = (0..rows.len()).collect();
    let mut ids = BTreeMap::new();
    let mut prompts = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        for (map, key) in [(&mut ids, normalize(&row.id)), (&mut prompts, normalize(&row.prompt))] {
            if let Some(&j) = map.get(&key) {
                let a = root(&mut parent, i); let b = root(&mut parent, j);
                parent[a] = b;
            } else { map.insert(key, i); }
        }
    }
    let mut groups: BTreeMap<usize, Vec<Row>> = BTreeMap::new();
    for (i, row) in rows.into_iter().enumerate() { groups.entry(root(&mut parent, i)).or_default().push(row); }
    let (mut train, mut validation, mut test) = (Vec::new(), Vec::new(), Vec::new());
    let (mut conflicts, mut duplicates) = (0, 0);
    for mut group in groups.into_values() {
        if group.iter().any(|r| r.task != group[0].task) { conflicts += group.len(); continue; }
        group.sort_by_key(|r| (normalize(&r.prompt), normalize(&r.id), r.prompt.clone(), r.id.clone()));
        duplicates += group.len() - 1;
        let row = group.remove(0);
        let key = format!("{}\0{}", normalize(&row.id), normalize(&row.prompt));
        match stable_hash(&key) % 10 { 0 => test.push(row), 1 => validation.push(row), _ => train.push(row) }
    }
    for set in [&mut train, &mut validation, &mut test] { set.sort_by_key(|r| (normalize(&r.prompt), normalize(&r.id))); }
    (train, validation, test, conflicts, duplicates)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str, prompt: &str, task: TaskType) -> Row { Row { id: id.into(), prompt: prompt.into(), task } }
    #[test]
    fn excludes_transitive_conflicts_and_deduplicates_before_split() {
        let rows = vec![row("a", "hello world", TaskType::Explain), row("b", "HELLO  WORLD", TaskType::Explain), row("b", "different", TaskType::Security), row("c", "safe", TaskType::Feature), row("d", "SAFE", TaskType::Feature)];
        let (a,b,c,conflicts,duplicates) = split(rows.clone());
        assert_eq!((a.len()+b.len()+c.len(), conflicts, duplicates), (1,3,1));
        let (x,y,z,_,_) = split(rows.into_iter().rev().collect());
        assert_eq!((a.len(),b.len(),c.len()), (x.len(),y.len(),z.len()));
    }
}
