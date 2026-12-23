//! `cargo xtask <command> [args]`: the repository's own tooling. Each command lives in its own
//! module and takes the arguments after its name; `cargo xtask help` lists them.

mod util;

mod acp_test;
mod arch_ratchet;
mod baseline;
mod bench;
mod budget;
mod comment_policy;
mod drive;
mod feature_map;
mod gate_scope;
mod move_check;
mod orch_report;
mod parity;
mod provider_eval;
mod pty_fuzz;
mod pty_ux;
mod router_ab;
mod task_type_accuracy;
mod team_accuracy;
mod local_classifier;

/// A command: its name, a one-line summary, and its entry point (the exit code it ends with).
struct Command {
    name: &'static str,
    about: &'static str,
    run: fn(&[String]) -> anyhow::Result<i32>,
}

const COMMANDS: &[Command] = &[
    Command { name: "local-classifier", about: "train and evaluate an offline local classifier", run: local_classifier::main },
    Command { name: "gate-scope", about: "what the gate has to run for the files a branch changed", run: gate_scope::main },
    Command { name: "arch-ratchet", about: "the architecture baseline may only shrink", run: arch_ratchet::main },
    Command { name: "comment-policy", about: "ban non-doc `//` comments in Rust source", run: comment_policy::main },
    Command { name: "feature-map", about: "keep docs/features.md in sync with the command table", run: feature_map::main },
    Command { name: "budget", about: "size budgets: lines per file and per function", run: budget::main },
    Command { name: "move-check", about: "check that a commit only moves code", run: move_check::main },
    Command { name: "parity", about: "compare the working tree's binaries with a revision", run: parity::main },
    Command { name: "pty", about: "the terminal UX suite: Kael over a real pseudo-terminal", run: pty_ux::main },
    Command { name: "pty-fuzz", about: "property-based TUI fuzzing over a real pseudo-terminal", run: pty_fuzz::main },
    Command { name: "drive", about: "drive Kael's TUI over a real PTY and print the screen", run: drive::main },
    Command { name: "acp-test", about: "drive the real kael-acp binary as an editor would", run: acp_test::main },
    Command { name: "bench", about: "the audit log's quality metrics", run: bench::main },
    Command { name: "baseline", about: "run a fixed task set on fixed providers and record it", run: baseline::main },
    Command { name: "orch-report", about: "does orchestrate mode save money", run: orch_report::main },
    Command { name: "task-type-accuracy", about: "does Jev's task_type judgment agree with the labels", run: task_type_accuracy::main },
    Command { name: "team-accuracy", about: "how often Jev is right about swarms and risky work", run: team_accuracy::main },
    Command { name: "router-ab", about: "does the router beat a pinned model on real past commits", run: router_ab::main },
    Command { name: "provider-eval", about: "measure the provider routing table from data", run: provider_eval::main },
];

fn usage() -> String {
    let width = COMMANDS.iter().map(|c| c.name.len()).max().unwrap_or(0);
    let mut out = String::from("usage: cargo xtask <command> [args]\n\ncommands:\n");
    for c in COMMANDS {
        out.push_str(&format!("  {:width$}  {}\n", c.name, c.about));
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(name) = args.first() else {
        eprint!("{}", usage());
        std::process::exit(2);
    };
    if matches!(name.as_str(), "help" | "-h" | "--help") {
        print!("{}", usage());
        return;
    }
    let Some(command) = COMMANDS.iter().find(|c| c.name == name) else {
        eprint!("unknown command: {name}\n\n{}", usage());
        std::process::exit(2);
    };
    let code = match (command.run)(&args[1..]) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{}: {e:#}", command.name);
            1
        }
    };
    std::process::exit(code);
}
