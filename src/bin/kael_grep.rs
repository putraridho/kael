//! `kael-grep`: fast, gitignore-aware, token-capped code search.

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use kael::shared::infrastructure::grep::{help_text, parse_args, run_to_writer, CliAction};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match parse_args(&args) {
        Ok(CliAction::Help) => {
            println!("{}", help_text());
            return ExitCode::SUCCESS;
        }
        Ok(CliAction::Version) => {
            println!("kael-grep {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(CliAction::Run(opts)) => opts,
        Err(msg) => {
            eprintln!("kael-grep: {msg}");
            return ExitCode::from(2);
        }
    };

    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let result = run_to_writer(&opts, &mut out);
    let _ = out.flush();
    match result {
        Ok(outcome) => {
            for line in outcome.messages(opts.quiet) {
                eprintln!("kael-grep: {line}");
            }
            ExitCode::from(outcome.exit_code(opts.quiet))
        }
        Err(msg) => {
            eprintln!("kael-grep: {msg}");
            ExitCode::from(2)
        }
    }
}
