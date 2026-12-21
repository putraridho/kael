//! Timing harnesses for the per-call and start-up paths (`--ignored`, run with `--release`).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::application::extension_hooks::Hooks;
use crate::application::extension_library::Library;
use crate::application::extensions::Places;
use crate::domain::permission_rule::{allowed_by, split_rules};

fn best_of(runs: usize, mut f: impl FnMut()) -> Duration {
    (0..runs).map(|_| { let t = Instant::now(); f(); t.elapsed() }).min().unwrap()
}

/// 50 rules: bare tools, prefixes, exact commands and wildcards, as a `CODE_ALLOWED_TOOLS` list.
fn fifty_rules() -> Vec<String> {
    let mut list = String::from("Edit Write Read Grep Glob WebSearch mcp__kael__delegate ");
    for p in ["git status", "git diff", "git log", "cargo test", "cargo build", "cargo check", "cargo clippy", "npm test", "npm run lint", "ls", "cat", "head", "tail", "wc", "rg", "grep", "find", "pytest", "go test", "make"] {
        list.push_str(&format!("Bash({p}:*) "));
    }
    for e in ["cargo fmt", "npm ci", "pnpm install", "yarn", "uv sync", "go mod tidy", "make clean", "git fetch", "git pull --ff-only", "true"] {
        list.push_str(&format!("Bash({e}) "));
    }
    for w in ["python3 *", "node *.js", "bash scripts/*.sh", "deno run *", "ruby *", "echo *", "printf *", "./gradlew *", "mvn -q *", "docker ps *", "kubectl get *", "jq *", "sed -n *"] {
        list.push_str(&format!("Bash({w}) "));
    }
    split_rules(&list)
}

const CALLS: [(&str, Option<&str>); 8] = [
    ("Bash", Some("cargo test -p kael-approval --release")),
    ("Bash", Some("git status --short && git diff --stat | head -20")),
    ("Bash", Some("python3 -c 'print(1)'")),
    ("Bash", Some("rm -rf build")),
    ("Bash", Some("sed -n 1,20p src/lib.rs")),
    ("Edit", None),
    ("WebFetch", None),
    ("Bash", Some("npm ci")),
];

#[test]
#[ignore]
fn time_permission_checks() {
    let rules = fifty_rules();
    assert_eq!(rules.len(), 50);
    let mut allowed = 0usize;
    let took = best_of(5, || {
        for i in 0..100_000 {
            let (tool, command) = CALLS[i % CALLS.len()];
            allowed += usize::from(allowed_by(std::hint::black_box(&rules), tool, command));
        }
    });
    eprintln!("100k allowed_by over 50 rules: {took:?} ({allowed} allowed)");
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
#[ignore]
fn time_start_up_loading() {
    let root = std::env::temp_dir().join(format!("jev-approval-perf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (project, user) = (root.join("proj"), root.join("cfg"));
    write(&user.join("hooks.json"), r#"{"hooks":[{"event":"post_tool","run":"true"}]}"#);
    write(&project.join(".jev/hooks.json"), r#"{"hooks":[{"event":"pre_tool","tool":"Bash","run":"./guard.sh"}]}"#);
    write(&project.join(".claude/settings.json"), r#"{"permissions":{"allow":["Bash(ls:*)"]},"env":{"A":"1"},"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"command":"x"}]}]}}"#);
    write(&user.join("trusted-projects"), &(0..30).map(|i| format!("/elsewhere/{i}\tabc\tdef\n")).collect::<String>());
    for e in 0..20 {
        let ext = user.join("extensions").join(format!("ext-{e:02}"));
        write(&ext.join("kael-extension.json"), "{}");
        for c in 0..3 {
            write(&ext.join(format!("commands/cmd-{e}-{c}.md")), &format!("---\ndescription: command {c}\n---\nDo thing {c} with $ARGUMENTS.\n"));
        }
        write(&ext.join(format!("skills/skill-{e}/SKILL.md")), "---\ndescription: a skill\n---\nKnow-how.\n");
        write(&ext.join(format!("recipes/recipe-{e}.md")), "intro\n## one\nfirst\n## two\nsecond\n");
    }
    let places = Places { project, user: Some(user) };
    let hooks = best_of(50, || { std::hint::black_box(Hooks::load(&places)); });
    let lib = best_of(50, || { std::hint::black_box(Library::discover(&places, &["/help", "/mode"])); });
    eprintln!("Hooks::load: {hooks:?}; Library::discover with 20 extensions ({} entries): {lib:?}", Library::discover(&places, &[]).entries.len());
    let _ = std::fs::remove_dir_all(&root);
}
