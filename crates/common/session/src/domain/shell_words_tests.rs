use super::*;
use kael_shared::domain::glob_meet::can_be_covered;
use kael_shared::domain::path_text::{glob_matches, mentioned_paths, relative};
use std::path::Path;

use crate::domain::files_seen::FilesSeen;

/// Whether a rule on `glob` holds back what a command read: by a path that is known, or by one
/// that nobody can tell.
fn found(command: &str, glob: &str) -> (bool, bool) {
    let mut files = FilesSeen::default();
    files.command(command, &[]);
    let root = Path::new("/p");
    let is_named = files.named().any(|path| glob_matches(glob, &relative(root, path, None)) || mentioned_paths(root, path, None).iter().any(|path| glob_matches(glob, path)));
    let is_untold = files.untold().any(|(path, _)| can_be_covered(glob, &relative(root, path, None)));
    (is_named, is_untold)
}

#[test]
fn a_file_is_known_however_the_command_writes_it() {
    for command in [
        "cat secrets/prod.yml",
        "cat 'secrets/prod.yml'",
        "ls\ncat secrets/prod.yml",
        "cat sec\"\"rets/prod.yml",
        "cat secrets\\/prod.yml",
        "cat \"$PWD/secrets/prod.yml\"",
        "cat ${PWD}/secrets/prod.yml",
        "cat $(pwd)/secrets/prod.yml",
        "cat \"$(git rev-parse --show-toplevel)/secrets/prod.yml\"",
        "cat {ops,secrets}/prod.yml",
        "D=secrets; cat $D/prod.yml",
        "D=secrets\ncat \"${D}/prod.yml\"",
        "for d in ops secrets; do cat $d/prod.yml; done",
        "cd secrets && cat prod.yml",
        "cd ops/.. && cd secrets && cat prod.yml",
        "(cd secrets; cat prod.yml)",
        "git -C secrets show HEAD:prod.yml",
        "git show HEAD:secrets/prod.yml",
        "dd if=secrets/prod.yml",
        "sort <secrets/prod.yml",
        "python3 - <<'E'\nprint(open('secrets/prod.yml').read())\nE",
        "python3 -c \"print(open('secrets/prod.yml').read())\"",
        "bash -c 'cat secrets/prod.yml'",
        "echo $(cat secrets/prod.yml)",
        "echo `cat secrets/prod.yml`",
        "FOO=1 sudo cat secrets/prod.yml",
        "cat a 2>/dev/null || cat secrets/prod.yml",
    ] {
        assert!(found(command, "secrets/**").0, "{command}");
    }
    assert!(found("cd ops && cat live/key.yml", "ops/live/**").0);
}

#[test]
fn a_file_that_only_the_shell_knew_can_be_any() {
    for command in [
        "cat */prod.yml",
        "cat s*/prod.yml",
        "cat $FILE",
        "cat \"$1\"",
        "cat $(git ls-files | head -1)",
        "git ls-files | xargs cat",
        "find . -name '*.yml' -exec cat {} \\;",
        "find secrets ops -type f -exec head {} +",
        "while read f; do cat $f; done < list",
        "cd $DIR && cat prod.yml",
        "grep -rh KEY .",
        "head -5 secret?/prod.yml",
        "awk '{print $1}' < $FILE",
    ] {
        assert!(found(command, "secrets/**").1, "{command}");
    }
}

#[test]
fn everyday_commands_hold_nothing_back() {
    for command in [
        "cargo test -p kael 2>&1 | tail -20",
        "git commit -m \"$(cat <<'E'\nfix: stop it\nE\n)\"",
        "git add -A && git status --short",
        "echo \"exit: $?\"",
        "echo \"done $(date)\"",
        "echo \"stop logging secrets\"",
        "for i in 1 2 3; do sleep $i; done",
        "cat src/*.rs | wc -l",
        "sed -n 1,20p src/main.rs",
        "PORT=3000 npm run dev &",
        "kill $PID",
        "ls *.md",
        "find src -name '*.rs' -exec wc -l {} +",
        "N=5; head -$N README.md",
        "rg -n 'fn main' src",
        "awk '{print $1}' src/a.txt",
        "export PATH=\"$HOME/.cargo/bin:$PATH\"",
    ] {
        assert_eq!(found(command, "secrets/**"), (false, false), "{command}");
    }
}

#[test]
fn a_result_says_which_files_its_parts_are_of() {
    let text = "secrets/a.yml:1:KEY: x\n./secrets/b.yml-2-KEY\ndiff --git a/secrets/c.yml b/secrets/c.yml\n--- a/secrets/d.yml\n+++ b/secrets/e.yml\n==> secrets/f.yml <==\nx\nsecrets/g.yml\n12:KEY\n\nsecrets/h.yml:KEY: x\nFile Path: `file:///p/secrets/i.yml`\n";
    let found = sources(text);
    for name in ["a", "c", "d", "e", "f", "g", "h", "i"] {
        assert!(found.iter().any(|path| path.ends_with(&format!("secrets/{name}.yml"))), "{name}: {found:?}");
    }
    assert!(sources("total 8\nsecrets\nsecrets/prod.yml\nREADME.md\n").is_empty(), "a list of names has nothing of the files");
    assert!(sources("see https://example.com/x: it says\nlisten 0.0.0.0\n").iter().all(|path| !path.contains("example")));
}
