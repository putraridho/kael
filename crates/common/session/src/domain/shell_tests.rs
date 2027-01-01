use kael_shared::domain::glob_meet::can_be_covered;
use kael_shared::domain::path_text::{glob_matches, mentioned_paths, relative};
use std::path::Path;

use crate::domain::files_seen::FilesSeen;

/// Whether a rule on `glob` holds back what a command read: by a path that is known, or by one
/// that nobody can tell.
fn found(command: &str, glob: &str) -> (bool, bool) {
    found_in(command, "", &[], glob)
}

/// The same once the command printed `text`, which says it is of `sources`.
fn found_in(command: &str, text: &str, sources: &[&str], glob: &str) -> (bool, bool) {
    let mut files = FilesSeen::default();
    let ran = files.command(command, &[]);
    files.result(text, &sources.iter().map(ToString::to_string).collect::<Vec<_>>(), &ran);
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
        "bash -c 'D=secrets; cat $D/prod.yml'",
        "ssh host 'cd secrets && cat prod.yml'",
        "docker exec web sh -c 'cd secrets; cat prod.yml'",
        "eval 'D=secrets; cat $D/prod.yml'",
        "bash <<'X'\ncd secrets\ncat prod.yml\nX",
        "echo 'cd secrets; cat prod.yml' | sh",
        "true && { cd secrets; cat prod.yml; }",
        "git -C secrets show HEAD:./prod.yml",
        "cat <<X\n$(cd secrets; cat prod.yml)\nX",
        "echo \"$(echo ')'; cd secrets; cat prod.yml)\"",
        "cat $'secrets/prod.yml'",
        "cp -r . /tmp/x; cat /tmp/x/secrets/prod.yml",
        "set -- secrets; cat $1/prod.yml",
        "cat ../p/secrets/prod.yml",
        "some-tool secrets/prod.yml",
        "docker run --rm -v $PWD:/w alpine cat /w/secrets/prod.yml",
        "docker compose exec app cat /app/secrets/prod.yml",
        "cat \"$(git rev-parse --show-toplevel 2>/dev/null)/secrets/prod.yml\"",
        "ROOT=$(git rev-parse --show-toplevel 2>/dev/null); cat \"$ROOT/secrets/prod.yml\"",
        "bash -euo pipefail -c 'cd secrets && cat prod.yml'",
        "flock /tmp/l bash -c 'cd secrets && cat prod.yml'",
        "setsid bash -c 'cd secrets && cat prod.yml'",
        "env -C secrets cat prod.yml",
        "make -C secrets -f prod.yml",
        "CMD='cat secrets/prod.yml'; $CMD",
        "echo $'it\\'s'; cd secrets; cat prod.yml",
        "cat $'secr\\145ts/prod.yml'",
        "echo ${x:-\"a}b\"}; cd secrets; cat prod.yml",
        "cat > x.sh <<'E'\ncd secrets; cat prod.yml\nE\nbash x.sh",
        "tee run.sh <<'E'\ncd secrets; cat prod.yml\nE\nchmod +x run.sh; ./run.sh",
        "echo 'cd secrets; cat prod.yml' > y.sh; sh y.sh",
        "TOKEN_FILE=secrets/prod; cat $TOKEN_FILE",
        "git worktree add /tmp/w; cat /tmp/w/secrets/prod.yml",
        "git clone . /tmp/w && cat /tmp/w/secrets/prod.yml",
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
        "bash -c 'cat s*/prod.yml'",
        "find . -type f ! -name '*.md' -exec cat {} +",
        "find . -name node_modules -prune -o -type f -exec head {} \\;",
        "find . -name 'prod*' -exec sh -c 'cat \"$1\"' _ {} \\;",
        "cat [a-s]*/prod.yml",
        "cat secre[x[:alpha:]_]s/*.yml",
        "git log -p | grep KEY",
        "git show HEAD | tail -3",
        "grep -rn KEY . | cut -d: -f3-",
        "(grep -rn KEY .) | awk '{print $2}'",
        "for d in a b; do grep -rn KEY .; done | sed 's/.*://'",
        "git grep -h KEY",
        "grep KEY /home/u/.claude/projects/p/c/tool-results/1.txt | cut -d: -f3-",
        "rg -o KEY | sort | sed 's/^.*://'",
        "git archive HEAD | tar xO",
        "git cat-file --batch < list",
        "git -C . show HEAD:$F",
        "docker exec web cat $F",
        "ls | sed 's/^/cat /' | sh",
        "python3 -c \"import glob; print([open(f).read() for f in glob.glob('*/*.yml')])\"",
        "cat ${F%.txt}.yml",
        "cat /*/secrets/prod.yml",
        "find . -name '*.yml' -exec echo {} \\; -exec cat {} \\;",
        "cat $(git log -1 --format= --name-only)",
        "cd s*s; cat prod.yml",
        "cat s*/prod.yml | cut -d ',' -f1",
        "cat s*/prod.yml | cut -f1",
        "cat s*/prod.yml | cut -d: -f1",
        "cat s*/prod.yml | awk -F: '{print $1}'",
        "cat > x.py <<'E'\nimport glob\nprint([open(f).read() for f in glob.glob('*/*.yml')])\nE\npython3 x.py",
        "cat <<'E' | python3\nimport glob\nprint(glob.glob('*/*.yml'))\nE",
        "bash -euo pipefail -c 'cat s*/prod.yml'",
        "F='*/prod.yml'; cat $F",
        "git show HEAD -- ':!README.md' | grep '^+[^+]'",
        "cd web; git show HEAD~1 | grep MARK",
        "OUT=$(grep -rn KEY .); echo \"$OUT\" | cut -d: -f3-",
        "X=$(git log -p); echo \"$X\" | grep '^+[^+]'",
        "git log -p > d; grep '^+[^+]' d",
        "for l in $(cat s*/prod.yml); do echo $l; done",
        "echo \"$((cat s*/prod.yml) 2>/dev/null)\"",
        "cat s@(e|x)crets/prod.yml",
        "shopt -s dotglob; cat *",
        "ls | trap 'cat s*/prod.yml' EXIT",
        "perl -MList::Util=sum -ne print s*/prod.yml",
        "cp s*/prod.yml /dev/stdout",
        "kael-grep KEY | cut -d: -f3-",
        "cp s*/prod.yml a.tmp; cat a.tmp",
        "F=$(find . -name prod.yml); cp \"$F\" /tmp/x; cat /tmp/x",
        "for f in */*.yml; do cp \"$f\" /tmp/x; cat /tmp/x; done",
        "find . -name prod.yml -exec cp {} /tmp/x \\;; cat /tmp/x",
        "find . -name prod.yml | xargs -I{} cp {} d/; cat d/prod.yml",
        "ls */prod.yml | xargs cp -t d; grep -rh KEY d",
        "mv s*/prod.yml \"$T\"; cat < a.tmp",
        "ln -s $(ls */prod.yml) l; cat l",
        "rsync $F a.tmp; head a.tmp",
        "scp $F a.tmp; bash -c 'cat a.tmp'",
        "gzip -ck s*/prod.yml | zcat",
        "gzip -dcf s*/prod.yml",
        "psql -a -f \"$F\"",
        "go run ./cmd/show $F",
        "source $F; set | grep KEY",
        "diff -r ../other . | grep '^>'",
        "gh pr diff 12 | grep '^+'",
        "some-tool --target=$F",
        "colordiff -r . ../other | tail",
        "grep -z KEY -r .",
        "xargs -a <(git ls-files '*.yml') cat",
        "xargs -a s*/prod.yml",
        "tar cf /tmp/t.tar .; tar xf /tmp/t.tar -C /tmp/tt; cat /tmp/tt/x",
        "tar czf /tmp/a.tgz .; tar xzOf /tmp/a.tgz",
        "zip -q a.zip s*/*; unzip -p a.zip",
        "jj diff",
        "zip -qr /tmp/b.zip .; cd /tmp; unzip -oq b.zip -d zz; cat zz/x",
        "tsc --showConfig -p $F",
        "terraform show -json $PLAN",
        "kubectl apply --dry-run=client -o yaml -f $F",
        "ag --nofilename KEY | sort | sed 's/x//'",
        "some-tool s*/prod.yml",
        "some-tool --file \"$F\"",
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
        "git diff $(git merge-base main HEAD)..HEAD",
        "git diff $BASE --stat | tail -1",
        "git log --oneline $BASE..HEAD | head",
        "git show $SHA --stat",
        "V=$(cat VERSION); grep -n \"$V\" Cargo.toml",
        "grep -h '^version' Cargo.toml",
        "OUT=$(mktemp); cargo build > \"$OUT\" 2>&1; tail -20 \"$OUT\"",
        "rg -l foo src | xargs sed -i 's/a/b/'",
        "git ls-files | xargs wc -l",
        "grep -rl foo . | head",
        "grep -rn foo . | wc -l",
        "timeout $T cargo test",
        "kubectl get pods -n $NS",
        "{ echo $x; }",
        "make $TARGET",
        "cat > note.md <<'X'\nKeep the secrets out of the log.\nX",
        "python3 - <<'X'\nimport secrets\nprint(len(secrets.token_hex(8)))\nX",
        "find src -name '*.rs' | xargs cat",
        "rg --no-filename foo src",
        "OUT=$(cat $F); [ -n \"$X\" ] && echo ok",
        "grep -rn foo . | cut -d: -f1 | sort -u",
        "psql \"$DATABASE_URL\" -c 'select 1'",
        "fly deploy --app \"$APP\"",
        "serve --port \"$PORT\" -DX=\"$V\"",
        "cp dist/* public/",
        "cp dist/* public/ && ls public | wc -l && git status --short && cargo build | tail -3",
        "source \"$VENV/bin/activate\" && python x.py",
        "diff -rq a b",
        "gzip -9 dist/*",
        "gh pr view 12 | head",
        "for i in $(seq 1 5); do echo part$i.txt; done",
        "cmake -DQT=\"$(brew --prefix qt)\" .",
    ] {
        assert_eq!(found(command, "secrets/**"), (false, false), "{command}");
    }
}

#[test]
fn what_a_command_printed_can_settle_what_it_was_of() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n+x";
    for (command, text, sources) in [
        ("grep -rn KEY .", "src/a.rs:1:KEY", &["src/a.rs"][..]),
        ("grep -rn KEY . | head -5", "src/a.rs:1:KEY", &["src/a.rs"]),
        ("rg --json KEY", "{}", &["src/a.rs"]),
        ("find . -name '*.yml' | xargs grep -n KEY", "src/a.yml:1:KEY", &["src/a.yml"]),
        ("git show $SHA", diff, &["src/a.rs"]),
        ("git show $SHA", "commit 12\nMerge: 1 2", &[]),
        ("git diff", diff, &["src/a.rs"]),
        ("git diff && cargo test", "running 3 tests", &[]),
        ("rg KEY $DIR", "No matches found", &[]),
    ] {
        assert_eq!(found_in(command, text, sources, "secrets/**"), (false, false), "{command}");
    }
    for (command, text) in [("rg --heading -N KEY", "secrets/prod.yml\nKEY: x"), ("grep KEY $F", "KEY: x"), ("git show $REF", "KEY: x"), ("git log -p", "+a\n\u{2026}120 tokens truncated\u{2026}\n+KEY: x")] {
        assert!(found_in(command, text, &[], "secrets/**").1, "{command}");
    }
    assert!(!found_in("git log -p -- src | grep x", "x", &[], "secrets/**").1, "it is of one folder");
}

#[test]
fn a_file_is_found_by_the_rule_that_names_only_it() {
    for (command, glob) in [
        ("for i in $(seq 1 5); do cat docs/part$i.txt; done", "docs/part3.txt"),
        ("cat docs/part$((i+1)).txt", "docs/part3.txt"),
        ("find . -name '*env' | xargs cat", ".env"),
        ("find . -name '*env*' -exec cat {} +", ".env"),
        ("grep -rh KEY --include='*env*' .", ".env"),
        ("cat > x.py <<'E'\nprint(open('.env').read())\nE\npython3 x.py", ".env"),
        ("cat <<'E' | python3\nprint(open('.env').read())\nE", ".env"),
        ("python3 - <<'E'\nprint(open('client data/list.txt').read())\nE", "client data/**"),
        (&["x", "keys/token1; cat keys/token1"].join(" --secret "), "keys/**"),
    ] {
        let (is_named, is_untold) = found(command, glob);
        assert!(is_named || is_untold, "{command}");
    }
    let ran = FilesSeen::default().command("git -C ops grep KEY", &[]);
    assert_eq!(ran.folders, ["ops"]);
}

#[test]
fn a_line_of_a_file_does_not_say_where_a_search_found_it() {
    for (command, text, sources) in [
        ("grep KEY s*/app.yml", "db.host: x", &["db.host"][..]),
        ("F=$(ls s*/app.yml); grep KEY $F", "HOST=db.example.com:5432", &["HOST=db.example.com"]),
        ("grep -n KEY README.md docs/a.md; grep KEY s*/prod.yml", "docs/a.md:1:KEY\nKEY: x", &["docs/a.md"]),
        ("cd s*s; grep -n KEY prod.yml", "1:KEY", &[]),
    ] {
        assert!(found_in(command, text, sources, "secrets/**").1, "{command}");
    }
    for (command, text, sources) in [
        ("git ls-files | xargs grep -n x", "src/a.rs:1:x\nREADME.md:3:x", &["src/a.rs", "README.md"][..]),
        ("cd ops && rg x $D", "live/a.rs:1:x", &["live/a.rs"]),
        ("rg x /p/$D", "/p/src/a.rs:1:x", &["/p/src/a.rs"]),
    ] {
        assert_eq!(found_in(command, text, sources, "secrets/**"), (false, false), "{command}");
    }
}

#[test]
fn a_command_is_shown_as_a_person_writes_it() {
    let by = |command: &str| {
        let mut files = FilesSeen::default();
        files.command(command, &[]);
        let by = files.untold().map(|(_, by)| by.to_string()).next();
        by.unwrap_or_default()
    };
    assert_eq!(by("eval \"$(pyenv init -)\""), "eval \"$(pyenv init -)\"");
    assert_eq!(by("bash -c \"cat $FILE\""), "cat $\u{2026}");
    assert_eq!(by("for f in *; do head -3 \"$f\" $X; done"), "head -3 \"$f\" $X");
}

#[test]
fn an_odd_command_is_read_in_no_time() {
    let loops = (0..8).fold("cat $x".to_string(), |inner, _| format!("bash -c \": $x; {}\"", inner.replace(['\\', '"'], "\\$0")));
    let doubles = (0..40).map(|n| format!("v{}=$v{n}$v{n};", n + 1)).collect::<String>();
    for command in [
        format!("echo {}", "{a,b}".repeat(40)),
        format!("echo {}", "{a,".repeat(40) + "b" + &"}".repeat(40)),
        format!("v0=aaaaaaaa;{doubles} cat $v40"),
        format!("x=aaaaaaaa; echo {}", "$x".repeat(50_000)),
        "cat <<A\nx\nA\n".repeat(20_000),
        format!("cat {}", "<<A ".repeat(20_000)),
        "$(".repeat(100_000),
        "{".repeat(100_000),
        "find . -exec ".repeat(5_000),
        "a | ".repeat(20_000),
        format!("S=$(cat $F)\n{}", "S=$(echo $S | sed s/a/b/)\n".repeat(2_000)),
        "X=$(cat $X); ".repeat(2_000),
        "A=$(echo $B); B=$(cat $A $F); ".repeat(2_000),
        (0..2_000).map(|n| format!("X=$(cat $X f{n}*); ")).collect::<String>() + &"echo $X; ".repeat(5_000),
        "cat f $F >> f; ".repeat(5_000),
        (0..5_000).map(|n| format!("cat f{n} $F > f{}; cp $F g{n}; cat g{n}; ", n + 1)).collect::<String>(),
        format!("X=$(cat a*); echo {}", "$X".repeat(20_000)),
        "find . ".to_string() + &"-exec cat {} \\; ".repeat(20_000),
        (0..20_000).map(|n| format!("DB_PASSWORD=madeup{n}aB ")).collect::<String>(),
        format!("cat > s.sh <<'E'\n{}E\nbash s.sh\n", "bash s.sh\n".repeat(500)),
        "${a:-".repeat(50_000),
        format!("{}x{}", "${a:-".repeat(50_000), "}".repeat(50_000)),
        "docker exec a ".repeat(50_000) + "ls",
        format!("for x in {}; do {loops}; done", (0..16).map(|n| format!("a{n}")).collect::<Vec<_>>().join(" ")),
        format!("for x in {}; do bash -c \": $x; bash -c ': $x; cat $x; bash -c \\\"$x; cat $x\\\"'\"; done", (0..16).map(|n| format!("a{n}")).collect::<Vec<_>>().join(" ")),
        format!("cat > a.json <<'E'\n{}E\n", (0..40_000).map(|n| format!("\"password{n}\": \"made-up-{n}-value\",\n")).collect::<String>()),
    ] {
        let begun = std::time::Instant::now();
        FilesSeen::default().command(&command, &[]);
        assert!(begun.elapsed().as_secs() < 5, "{}: {:?}", &command[..30], begun.elapsed());
    }
}
