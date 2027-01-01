//! The command line both `kael check` and the repository's `cargo xtask` run.

pub mod comment_policy_cli;
pub mod diff_slop_cli;
pub mod feature_map_cli;

/// What a check printed and the exit code it ends with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

impl Outcome {
    pub fn ok(stdout: String) -> Outcome {
        Outcome { stdout, stderr: String::new(), code: 0 }
    }

    pub fn failed(stdout: String) -> Outcome {
        Outcome { stdout, stderr: String::new(), code: 1 }
    }

    pub fn usage(stderr: String) -> Outcome {
        Outcome { stdout: String::new(), stderr, code: 2 }
    }

    /// Print it and return the exit code.
    pub fn print(&self) -> i32 {
        print!("{}", self.stdout);
        eprint!("{}", self.stderr);
        self.code
    }
}

pub use crate::domain::builtin::Builtin;

impl Builtin {
    /// Run it over `project` (or the folder its arguments name) as `program` (`kael check`).
    pub fn run(self, args: &[String], project: &std::path::Path, program: &str) -> Outcome {
        match self {
            Builtin::Comments => comment_policy_cli::run(args, project, comment_policy_cli::Naming { program: &format!("{program} comments") }),
            Builtin::FeatureMap => match args {
                [] => feature_map_cli::run(project),
                [dir] if !dir.starts_with('-') => feature_map_cli::run(std::path::Path::new(dir)),
                _ => Outcome::usage(format!("usage: {program} feature-map [dir]\n")),
            },
            Builtin::DiffSlop => diff_slop_cli::run(args, project, &format!("{program} diff-slop")),
        }
    }
}

/// How Kael runs its shipped checks from a shell: `kael check <name>`.
pub const PROGRAM: &str = "kael check";

impl Builtin {
    /// The shell command that runs this check in the current folder, as a worker or `/project check` runs it.
    pub fn command(self) -> String {
        format!("{PROGRAM} {}", self.name())
    }
}
