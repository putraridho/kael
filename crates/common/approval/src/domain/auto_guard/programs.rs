//! What Kael knows of programs: which only name files, which show or change them, and which run
//! another command.

/// Programs that never show or change what is in the files they name.
pub(super) const NAMES_ONLY: &[&str] = &[
    "ls", "eza", "exa", "stat", "test", "[", "[[", "echo", "printf", "file", "du", "df", "wc", "basename", "dirname", "realpath", "readlink", "tree", "which", "type",
    "command", "true", "false", ":", "exit", "return", "set", "unset", "wait", "sleep", "date", "pwd", "kill", "mkdir", "shasum", "md5sum", "sha1sum", "sha256sum", "sha512sum",
    "md5", "cksum", "export", "declare", "local", "readonly", "alias", "man", "id", "uname", "hostname", "ps", "lsof", "touch", "case", "read", "ssh-add", "find", "fd", "fdfind",
];

/// Programs that look for text: what comes first is no file.
pub(super) const SEARCHES: &[&str] = &["grep", "egrep", "fgrep", "rg", "ag", "ack", "kael-grep", "jev-grep"];

/// Programs whose first word is what they do with each line, unless a flag gives it; and the flags
/// that take a word, those that give that text first.
pub(super) const EDITS_LINES: &[(&str, &[&str], &[&str])] = &[
    ("sed", &["-e", "--expression"], &["-f", "--file", "-l"]), ("gsed", &["-e", "--expression"], &["-f", "--file", "-l"]),
    ("awk", &["-e", "--source"], &["-f", "-F", "-v"]), ("gawk", &["-e", "--source"], &["-f", "-F", "-v", "-i"]), ("mawk", &[], &["-f", "-F", "-v"]),
    ("jq", &[], &["-f", "--from-file", "--indent"]), ("yq", &[], &["--from-file"]),
];

/// Programs that change each file they name.
pub(super) const CHANGERS: &[&str] = &[
    "tee", "truncate", "chmod", "chown", "chgrp", "chattr", "setfacl", "patch", "vi", "vim", "nvim", "nano", "emacs", "ed", "ex", "code", "sponge", "tee-object",
    "set-content", "add-content", "out-file", "clear-content", "new-item", "ni", "sc", "ac",
];

pub(super) const DELETES: &[&str] = &["rm", "unlink", "rmdir", "shred", "trash", "srm", "rimraf", "remove-item", "ri", "del", "erase", "rd"];
pub(super) const COPIES: &[&str] = &["cp", "gcp", "install", "scp", "rsync", "ln", "mv", "gmv", "ditto", "copy-item", "cpi", "copy", "move-item", "mi", "move"];
pub(super) const MOVES: &[&str] = &["mv", "gmv", "move-item", "mi", "move"];
pub(super) const PACKS: &[&str] = &["tar", "gtar", "bsdtar", "zip", "7z"];
pub(super) const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "fish"];
pub(super) const POWERSHELLS: &[&str] = &["powershell", "pwsh"];

/// Programs that pass on what they are given, less some of it.
pub(super) const PASSES_ON: &[&str] = &["cat", "head", "tail", "sort", "uniq", "grep", "egrep", "fgrep", "rg", "sed", "awk", "tac", "tee", "xargs", "tr", "cut", "shuf"];

/// Programs that show what they are given in another form.
pub(super) const CONVERTS: &[&str] = &["jq", "yq", "gojq", "base64", "gbase64", "json.tool", "json_pp", "column", "fold", "xxd", "hexdump", "od", "strings", "gunzip", "openssl"];

/// Programs that run the code they are given as text, and the flags it comes with.
pub(super) const RUN_CODE: &[(&str, &[&str])] = &[
    ("python", &["-c"]), ("node", &["-e", "-p", "--eval", "--print", "-pe"]), ("deno", &["eval"]), ("bun", &["-e", "--eval"]), ("tsx", &["-e", "--eval"]), ("ruby", &["-e", "-ne", "-pe"]),
    ("perl", &["-e", "-E", "-ne", "-pe", "-pi", "-ie", "-i", "-0pe", "-0777pe"]), ("php", &["-r"]), ("osascript", &["-e"]), ("lua", &["-e"]), ("rscript", &["-e"]),
];

/// Flags and variables that give a program the login it works with; it doesn't show it.
pub(super) const LOGIN_FLAGS: &[&str] = &[
    "-i", "-F", "--kubeconfig", "--config", "--userconfig", "--identity", "--key", "--private-key", "--netrc-file", "--cert", "--cacert", "--env-file",
];
pub(super) const LOGIN_USERS: &[&str] = &[
    "ssh", "scp", "sftp", "rsync", "kubectl", "helm", "k9s", "kustomize", "docker", "podman", "npm", "pnpm", "yarn", "npx", "terraform", "ansible", "ansible-playbook", "curl", "sshfs", "mosh", "autossh",
];
pub(super) const LOGIN_VARIABLES: &[&str] = &[
    "KUBECONFIG", "DOCKER_CONFIG", "AWS_SHARED_CREDENTIALS_FILE", "AWS_CONFIG_FILE", "NPM_CONFIG_USERCONFIG", "GNUPGHOME", "PGPASSFILE", "GOOGLE_APPLICATION_CREDENTIALS", "GIT_SSH", "HOME", "SSH_AUTH_SOCK",
];

/// Words of the shell's own before a command.
pub(super) const KEYWORDS: &[&str] = &["if", "then", "else", "elif", "do", "while", "until", "!", "{", "}", "coproc"];

/// Programs that run the command after them: the subcommand that says so, where there is one, and
/// their flags that take a word.
const RUNNERS: &[(&str, &[&str], &[&str])] = &[
    ("sudo", &[], &["-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-T", "-U"]), ("doas", &[], &["-u", "-C"]), ("builtin", &[], &[]), ("noglob", &[], &[]), ("nohup", &[], &[]),
    ("time", &[], &["-f", "-o"]), ("exec", &[], &["-a"]), ("nice", &[], &["-n", "--adjustment"]), ("stdbuf", &[], &["-o", "-e", "-i"]), ("ionice", &[], &["-c", "-n", "-p"]),
    ("setsid", &[], &[]), ("caffeinate", &[], &["-t", "-w"]), ("npx", &[], &["-p", "--package"]), ("bunx", &[], &["-p", "--package"]), ("pnpx", &[], &[]), ("uvx", &[], &["--from", "--with"]),
    ("dotenv", &[], &["-e", "-f"]), ("unbuffer", &[], &[]), ("chronic", &[], &[]), ("xvfb-run", &[], &["-s", "-n"]), ("pnpm", &["exec", "dlx"], &[]), ("yarn", &["exec", "dlx"], &[]),
    ("npm", &["exec", "x"], &["-p", "--package"]), ("bun", &["x"], &[]), ("uv", &["run"], &["--with", "--python", "-p", "--group", "--extra"]), ("poetry", &["run"], &[]), ("pdm", &["run"], &[]),
    ("corepack", &[], &[]), ("volta", &["run"], &["--node", "--npm", "--pnpm", "--yarn"]), ("heroku", &["run"], &["-a", "--app", "-s", "--size"]), ("watch", &[], &["-n"]), ("strace", &[], &["-o", "-e"]), ("busybox", &[], &[]),
    ("hatch", &["run"], &[]), ("pipenv", &["run"], &[]), ("pipx", &["run"], &["--spec"]), ("bundle", &["exec"], &[]), ("mise", &["exec", "x"], &[]), ("direnv", &["exec"], &[]),
];

/// Tools of a project that `pnpm` and `yarn` run by their name alone, and `npm run` where a script
/// has it.
const PROJECT_TOOLS: &[&str] = &[
    "prisma", "vercel", "wrangler", "netlify", "firebase", "eas", "sequelize", "sequelize-cli", "typeorm", "knex", "drizzle-kit", "supabase", "lerna", "changeset", "semantic-release",
    "release-it", "rimraf", "sst", "serverless", "sls", "cdk", "cdktf", "tsx", "np", "vsce", "ovsx", "husky", "lefthook", "nx", "convex", "jsr",
];

/// The tool that `pnpm --filter web prisma …` or `npm run prisma -- …` runs, with its arguments.
fn project_tool(args: &[String]) -> Option<Vec<String>> {
    let mut args = after_flags(args, &["--filter", "-F", "-C", "--dir", "--cwd", "-w", "--workspace", "--prefix"]);
    let by_script = args.first().is_some_and(|sub| matches!(sub.as_str(), "run" | "run-script"));
    args = &args[usize::from(by_script)..];
    let tool = args.first().filter(|tool| PROJECT_TOOLS.contains(&program_of(tool).as_str()))?;
    let rest = args[1..].iter().enumerate().filter(|(at, arg)| !(by_script && *at == 0 && *arg == "--"));
    Some(std::iter::once(tool).chain(rest.map(|(_, arg)| arg)).cloned().collect())
}

/// The program a word names, without its folder, in lower case, and without a version (`x@latest`).
pub(super) fn program_of(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word).to_ascii_lowercase();
    let name = name.split_once('@').map_or(name.as_str(), |(name, _)| if name.is_empty() { word } else { name });
    name.strip_suffix(".exe").unwrap_or(name).to_string()
}

/// The arguments after a program's own flags, some of which take a word.
pub(super) fn after_flags<'a>(args: &'a [String], with_word: &[&str]) -> &'a [String] {
    let mut i = 0;
    while let Some(arg) = args.get(i).filter(|arg| arg.starts_with('-')) {
        i += if with_word.contains(&arg.as_str()) { 2 } else { 1 };
        if arg == "--" {
            break;
        }
    }
    args.get(i..).unwrap_or_default()
}

/// `sudo npx vercel --prod`: the program that is run in the end. What `env -S` holds is handed to
/// `script`, and so is what `npx -c` holds.
pub(super) fn past_runners(words: Vec<String>, script: &mut impl FnMut(&str)) -> Vec<String> {
    let mut words = words;
    for _ in 0..8 {
        let Some(first) = words.first().map(|word| program_of(word)) else { break };
        if matches!(first.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
            if let Some(tool) = project_tool(&words[1..]) {
                words = tool;
                continue;
            }
        }
        let rest = match first.as_str() {
            "env" => past_env(&words[1..], script),
            "command" if words.get(1).is_some_and(|arg| matches!(arg.as_str(), "-v" | "-V")) => break,
            "command" => after_flags(&words[1..], &[]),
            "timeout" => after_flags(&words[1..], &["-k", "-s", "--kill-after", "--signal"]).get(1..).unwrap_or_default(),
            _ if is_python(&first) && words.get(1).is_some_and(|arg| arg == "-m") => words.get(2..).unwrap_or_default(),
            "flock" => {
                let rest = after_flags(&words[1..], &["-w", "-E"]).get(1..).unwrap_or_default();
                if let [flag, text] = rest {
                    if flag == "-c" {
                        script(text);
                    }
                }
                rest
            }
            _ => {
                let Some((_, subs, with_word)) = RUNNERS.iter().find(|(name, subs, _)| *name == first && (subs.is_empty() || words.get(1).is_some_and(|sub| subs.contains(&sub.as_str())))) else { break };
                let args = &words[1 + usize::from(!subs.is_empty())..];
                if let Some(pair) = args.windows(2).find(|pair| matches!(first.as_str(), "npx" | "npm") && matches!(pair[0].as_str(), "-c" | "--call")) {
                    script(&pair[1]);
                }
                let rest = after_flags(args, with_word);
                let set = if first == "sudo" { rest.iter().take_while(|word| super::words::assignment(word).is_some()).count() } else { usize::from(first == "direnv") };
                rest.get(set..).unwrap_or_default()
            }
        };
        if rest.is_empty() {
            if first == "env" {
                words.truncate(1);
            }
            break;
        }
        words = rest.to_vec();
    }
    words
}

fn past_env<'a>(args: &'a [String], script: &mut impl FnMut(&str)) -> &'a [String] {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if arg == "--" {
            i += 1;
            break;
        }
        let cluster = arg.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
        let split = arg.strip_prefix("--split-string=").or_else(|| cluster.and_then(|rest| rest.split_once('S')).map(|(_, text)| text));
        if arg == "--split-string" || split == Some("") {
            let held = args[i + 1..].join(" ");
            script(&held);
            return &[];
        }
        if let Some(text) = split {
            script(&std::iter::once(text).chain(args[i + 1..].iter().map(String::as_str)).collect::<Vec<_>>().join(" "));
            return &[];
        }
        i += match cluster {
            Some(rest) if rest.ends_with(['u', 'C']) => 2,
            _ if matches!(arg.as_str(), "--unset" | "--chdir") => 2,
            _ if arg.starts_with(['-', '$']) || super::script::is_unknown(arg) || super::words::assignment(arg).is_some() => 1,
            _ => break,
        };
    }
    args.get(i..).unwrap_or_default()
}

/// The script a shell is given: after `-c`, or `None` when it reads a file or what it is given.
/// The words after it are `$0`, `$1` and so on.
pub(super) fn shell_script(args: &[String]) -> Option<(&str, &[String])> {
    let mut given = false;
    let mut i = 0;
    while let Some(arg) = args.get(i).filter(|arg| arg.starts_with(['-', '+'])) {
        if arg == "--" {
            i += 1;
            break;
        }
        let cluster = !arg.starts_with("--");
        given |= arg.starts_with('-') && cluster && arg.contains('c');
        i += if cluster && arg.ends_with(['o', 'O']) { 2 } else { 1 };
    }
    let script = args.get(i).filter(|_| given)?;
    Some((script, &args[i + 1..]))
}

pub(super) fn is_python(name: &str) -> bool {
    name == "py" || name.strip_prefix("python").is_some_and(|version| version.chars().all(|c| c.is_ascii_digit() || c == '.'))
}
