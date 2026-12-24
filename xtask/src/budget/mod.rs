//! Size budgets of DDD.md 9.2: production lines per file, lines per function.
//!
//! Run: `cargo xtask budget [--root src] [--max-file 400] [--max-fn 60] [--fail] [--max-offenders N]`
//!
//! Production code excludes the `#[cfg(test)]` module and items, found by brace matching on
//! code whose comments and strings were lexed away. Report mode (the default) exits 0.
//! `--fail` exits 1 on any offender; `--max-offenders N` exits 1 above N (the ratchet).
//! `--root` may be a glob such as `crates/*/*/src`.

mod lex;
mod walk;

use lex::analyse;
use std::path::PathBuf;

#[cfg(test)]
mod tests;

const USAGE: &str = "usage: budget [-h] [--root ROOT] [--max-file MAX_FILE] [--max-fn MAX_FN] [--fail] [--max-offenders MAX_OFFENDERS]";

/// What was asked on the command line.
struct Options {
    root: String,
    max_file: usize,
    max_fn: usize,
    fail: bool,
    max_offenders: Option<usize>,
}

enum Parsed {
    Run(Options),
    Help,
    Error(String),
}

fn number(flag: &str, value: Option<String>) -> Result<usize, String> {
    let value = value.ok_or_else(|| format!("argument {flag}: expected one argument"))?;
    value.parse().map_err(|_| format!("argument {flag}: invalid int value: '{value}'"))
}

fn parse(args: &[String]) -> Parsed {
    let mut options = Options { root: "src".into(), max_file: 400, max_fn: 60, fail: false, max_offenders: None };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || inline.clone().or_else(|| args.next().cloned());
        let result = match flag {
            "-h" | "--help" => return Parsed::Help,
            "--fail" => {
                options.fail = true;
                Ok(())
            }
            "--root" => value().map(|v| options.root = v).ok_or_else(|| "argument --root: expected one argument".to_string()),
            "--max-file" => number(flag, value()).map(|v| options.max_file = v),
            "--max-fn" => number(flag, value()).map(|v| options.max_fn = v),
            "--max-offenders" => number(flag, value()).map(|v| options.max_offenders = Some(v)),
            _ => Err(format!("unrecognized arguments: {arg}")),
        };
        if let Err(message) = result {
            return Parsed::Error(message);
        }
    }
    Parsed::Run(options)
}

/// A file over its line budget: production lines and path.
type FileOffender = (usize, String);
/// A function over its budget: length, `path:line` and name.
type FnOffender = (usize, String, String);

/// What scanning one folder found.
#[derive(Default)]
struct Scan {
    files: Vec<FileOffender>,
    fns: Vec<FnOffender>,
    scanned_files: usize,
    scanned_fns: usize,
}

fn scan(root: &std::path::Path, max_file: usize, max_fn: usize) -> Scan {
    let mut scan = Scan::default();
    for (path, shown) in walk::rust_files(root) {
        let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let (lines, found) = analyse(&text);
        scan.scanned_files += 1;
        scan.scanned_fns += found.len();
        if lines > max_file {
            scan.files.push((lines, shown.clone()));
        }
        scan.fns.extend(found.into_iter().filter(|f| f.2 > max_fn).map(|(name, first, length)| (length, format!("{shown}:{first}"), name)));
    }
    scan
}

fn roots(root: &str) -> Vec<PathBuf> {
    if root.contains(['*', '?', '[']) {
        walk::glob(root)
    } else {
        vec![walk::normalise(root)]
    }
}

/// Run `cargo xtask budget`.
pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let options = match parse(args) {
        Parsed::Run(options) => options,
        Parsed::Help => {
            println!("{USAGE}\n\nSize budgets of DDD.md 9.2: production lines per file, lines per function.");
            return Ok(0);
        }
        Parsed::Error(message) => {
            eprintln!("{USAGE}\nbudget: error: {message}");
            return Ok(2);
        }
    };
    let mut total = Scan::default();
    for root in roots(&options.root) {
        let found = scan(&root, options.max_file, options.max_fn);
        total.files.extend(found.files);
        total.fns.extend(found.fns);
        total.scanned_files += found.scanned_files;
        total.scanned_fns += found.scanned_fns;
    }
    total.files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    total.fns.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    println!("files over {} production lines:", options.max_file);
    for (lines, path) in &total.files {
        println!("  {lines:6}  {path}");
    }
    println!("functions over {} lines:", options.max_fn);
    for (length, place, name) in &total.fns {
        println!("  {length:6}  {place}  {name}");
    }
    let offenders = total.files.len() + total.fns.len();
    println!(
        "totals: {} files scanned, {} functions; {} file offenders, {} function offenders, {offenders} in all",
        total.scanned_files,
        total.scanned_fns,
        total.files.len(),
        total.fns.len()
    );
    let over_ratchet = options.max_offenders.is_some_and(|max| offenders > max);
    Ok(i32::from((options.fail && offenders > 0) || over_ratchet))
}
