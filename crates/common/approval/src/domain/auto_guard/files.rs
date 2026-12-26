//! What one program does to the files it names.

use std::path::{Path, PathBuf};

use crate::domain::auto_skip::{Refusal, Why};
use crate::domain::grantable::glob_matches;

use super::code::{self, Effect};
use super::command::{Io, Simple, There, Walk};
use super::places::Kind;
use super::programs::{is_python, CHANGERS, COPIES, DELETES, LOGIN_FLAGS, LOGIN_USERS, MOVES, NAMES_ONLY, PACKS, RUN_CODE, SEARCHES};
use super::{lasting, script, without_drive};

/// Longer than any path a system takes.
pub(super) const MAX_PATH: usize = 4_096;

/// Names of files with a login, to tell whether a search over the home folder is after one.
const LOGIN_FILES: &[&str] = &["id_rsa", "id_ed25519", "id_ecdsa", "credentials", ".credentials.json", "auth.json", ".netrc", ".npmrc", ".git-credentials", ".pgpass"];

/// Disks and their parts.
const DISKS: &[&str] = &["/dev/sd", "/dev/hd", "/dev/vd", "/dev/nvme", "/dev/disk", "/dev/rdisk", "/dev/mmcblk", "/dev/mapper/"];

/// What `find` names.
pub(super) struct Finds {
    pub files: Vec<String>,
    /// Nothing narrows it down: it takes all that is in its folders.
    everything: bool,
}

impl Walk<'_> {
    /// The path in `word`; `None` for a sentence, whatever it mentions.
    fn path(&self, word: &str) -> Option<PathBuf> {
        let sentence = word.contains(char::is_whitespace) && !word.split_whitespace().next().is_some_and(|start| start.starts_with(['/', '~', '.', '$']) && start.contains('/'));
        if sentence || word.contains(['"', '\n']) || word.len() > MAX_PATH || !self.step() {
            return None;
        }
        if let (Some(rest), Some(home)) = (word.strip_prefix("~/"), self.own_home()) {
            return self.ground().resolve(&format!("{home}/{rest}"), &self.folder);
        }
        self.ground().resolve(without_drive(word), &self.folder)
    }

    pub(super) fn shows(&self, word: &str) {
        let path = self.path(word).filter(|path| self.there != There::Container && self.ground().kind(path) == Some(Kind::Secret));
        self.found(path.map(|path| self.ground().shows(&path)));
    }

    /// Whether `word` is changed at all: what is on another machine is not one of these files.
    fn changes(&self, word: &str) -> bool {
        if self.there != There::Here {
            return false;
        }
        if DISKS.iter().any(|disk| word.starts_with(disk)) {
            self.found([Refusal::new(Why::CannotUndo, "wipes a disk")]);
            return true;
        }
        let path = self.path(word).filter(|path| self.ground().kind(path).is_some());
        let guarded = path.is_some();
        self.found(path.map(|path| self.ground().changes(&path)));
        guarded
    }

    /// A file is written: `appends` keeps what is in it.
    pub(super) fn writes(&self, word: &str, appends: bool) {
        if !self.changes(word) && !appends {
            self.replaces(word);
        }
    }

    /// A `.env` that is there already holds what git doesn't have.
    fn replaces(&self, word: &str) {
        let Some(path) = self.path(word).filter(|_| self.there == There::Here) else { return };
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with(".env") && self.ground().places.disk.0.real_path(&path).is_some() && self.ground().deletes(&path, false).is_some() {
            self.found([Refusal::new(Why::CannotUndo, format!("replaces {name}, which git usually doesn't have")).instead("Add lines to it, or change them in place.")]);
        }
    }

    /// Files a program reads among `args`: by themselves, or behind a flag.
    fn reads(&self, args: &[String]) {
        for file in args.iter().flat_map(|arg| candidates(arg)) {
            self.shows(file);
        }
    }

    /// What `simple` does to the files it names.
    pub(super) fn touches(&mut self, simple: &Simple, io: &Io) {
        let name = simple.program.as_str();
        if DELETES.contains(&name) {
            return self.deletes(simple);
        }
        if let Some((_, flags)) = RUN_CODE.iter().find(|(program, _)| name.strip_prefix(program).is_some_and(|version| version.chars().all(|c| c.is_ascii_digit() || c == '.'))) {
            return self.runs_code(simple, flags, io);
        }
        if name == "git" {
            return self.git(simple);
        }
        if NAMES_ONLY.contains(&name) {
            if name == "touch" {
                simple.operands().iter().for_each(|file| self.writes(file, true));
            }
            return;
        }
        if name == "apply_patch" {
            return self.applies(simple.args.first().map_or(io.text(), String::as_str));
        }
        if name == "dd" {
            for (key, file) in simple.args.iter().filter_map(|arg| arg.split_once('=')) {
                match key {
                    "of" => self.writes(file, true),
                    "if" => self.shows(file),
                    _ => {}
                }
            }
            return;
        }
        if COPIES.contains(&name) {
            return self.copies(simple);
        }
        if CHANGERS.contains(&name) {
            let appends = name != "tee" || simple.letter('a');
            return simple.operands().iter().for_each(|file| self.writes(file, appends));
        }
        let in_place = match name {
            "sed" | "gsed" => simple.letter('i') || simple.has(&["--in-place"]),
            "yq" | "jq" => simple.letter('i') || simple.has(&["--inplace"]),
            "gawk" | "awk" => simple.value_of(&["-i"]) == Some("inplace"),
            "ssh-keygen" => !['l', 'y', 'F'].iter().any(|letter| simple.letter(*letter)),
            _ => simple.has(&["--write", "--fix", "--in-place"]) || (matches!(name, "prettier" | "gofmt" | "goimports" | "shfmt" | "rustfmt" | "black") && simple.letter('w')),
        };
        let files = self.read_by(simple);
        if in_place {
            for file in files.iter().flat_map(|arg| candidates(arg)) {
                self.changes(file);
            }
        } else if name != "ssh-keygen" {
            self.reads(&files);
        }
        let unpacks = simple.letter('x') || simple.args.first().is_some_and(|arg| !arg.starts_with('-') && arg.contains('x'));
        self.gets(simple, unpacks);
        if PACKS.contains(&name) && !unpacks {
            self.whole_folders(&simple.operands());
        }
        let all_files = simple.letter('r') || simple.letter('R') || simple.has(&["--recursive"]);
        if (SEARCHES.contains(&name) && name != "rg" && all_files) || (name == "rg" && (simple.letter('u') || simple.letter('.') || simple.has(&["--hidden"]))) {
            self.searches(&files);
        }
    }

    /// A search over the whole home folder comes by every key in it.
    fn searches(&self, folders: &[String]) {
        let home = self.ground().home();
        let whole = folders.iter().filter_map(|folder| self.path(folder)).find(|folder| home.starts_with(folder) && !self.ground().in_project(home));
        self.found(whole.filter(|_| self.there != There::Container).map(|folder| self.ground().shows(&folder.join(".ssh")).instead("Search in a folder of it.")));
    }

    /// Files that a program writes because a flag names them.
    fn gets(&self, simple: &Simple, unpacks: bool) {
        let name = simple.program.as_str();
        let into = |folder: &str, file: &str| self.writes(&format!("{folder}/{file}"), false);
        let from_address = |address: &str| address.split(['?', '#']).next().and_then(|address| address.rsplit('/').next()).filter(|name| !name.is_empty()).map(String::from);
        let addresses = || simple.args.iter().filter(|arg| arg.contains("://"));
        let cluster = |letter: char| {
            let short = |arg: &&String| arg.starts_with('-') && !arg.starts_with("--");
            let beside = simple.args.iter().filter(short).find_map(|arg| arg[1..].strip_prefix(letter).filter(|file| !file.is_empty()));
            beside.or_else(|| simple.args.iter().position(|arg| short(&arg) && arg.ends_with(letter)).and_then(|at| simple.args.get(at + 1)).map(String::as_str))
        };
        match name {
            "curl" => {
                let given = simple.value_of(&["--output-dir"]);
                let folder = given.unwrap_or(".");
                if let Some(file) = simple.value_of(&["--output"]).or_else(|| cluster('o')) {
                    if given.is_some() { into(folder, file) } else { self.writes(file, false) }
                }
                if simple.letter('O') || simple.has(&["--remote-name", "--remote-name-all"]) {
                    addresses().filter_map(|address| from_address(address)).for_each(|file| into(folder, &file));
                }
            }
            "wget" => match simple.value_of(&["--output-document"]).or_else(|| cluster('O')) {
                Some(file) => self.writes(file, false),
                None => {
                    let folder = simple.value_of(&["-P", "--directory-prefix"]).unwrap_or(".");
                    addresses().filter_map(|address| from_address(address)).for_each(|file| into(folder, &file));
                }
            },
            "unzip" => simple.value_of(&["-d"]).into_iter().for_each(|folder| into(folder, "x")),
            "tar" | "gtar" | "bsdtar" if unpacks || simple.has(&["--extract"]) => {
                simple.value_of(&["-C", "--directory"]).into_iter().for_each(|folder| {
                    let home = self.path(folder).is_some_and(|folder| folder == self.ground().home());
                    into(folder, if home { ".profile" } else { "x" });
                });
            }
            "tar" | "gtar" | "bsdtar" => {}
            _ if SEARCHES.contains(&name) || LOGIN_USERS.contains(&name) => {}
            _ => simple.value_of(&["-o", "--output", "--out", "--outfile", "--out-file"]).into_iter().for_each(|file| self.writes(file, false)),
        }
    }

    /// `cp`, `mv` and the like: each source, and where it goes. Into a folder, a file keeps its name.
    fn copies(&self, simple: &Simple) {
        let name = simple.program.as_str();
        let mut operands = simple.operands();
        let over_net = matches!(name, "scp" | "rsync");
        if over_net {
            operands.retain(|file| !simple.args.windows(2).any(|pair| LOGIN_FLAGS.contains(&pair[0].as_str()) && pair[1] == *file) && *file != "ssh" && !file.starts_with("ssh "));
        }
        let to = match simple.value_of(&["-t", "--target-directory", "-Destination"]) {
            Some(folder) => {
                operands.retain(|file| *file != folder);
                folder
            }
            None if name == "ln" && operands.len() == 1 => ".",
            None => match operands.pop() {
                Some(to) => to,
                None => return,
            },
        };
        let remote = |file: &str| over_net && file.contains(':');
        let goes_away = MOVES.contains(&name) && to == "/dev/null";
        if simple.args.iter().any(|arg| arg.starts_with("--delete")) && name == "rsync" && !simple.letter('n') && !simple.has(&["--dry-run"]) {
            let gone = if remote(to) { Some(Refusal::new(Why::CannotUndo, "deletes files on another machine")) } else { self.path(to).and_then(|to| self.ground().deletes(&to.join("x"), true)) };
            self.found(gone);
        }
        let guarded = !remote(to) && self.changes(to);
        if !remote(to) && !guarded && name != "ln" {
            self.replaces(to);
        }
        for from in operands.into_iter().filter(|file| !remote(file)) {
            self.shows(from);
            if goes_away {
                self.deletes_one(from, true);
            } else if MOVES.contains(&name) {
                self.changes(from);
                self.takes_settings(from);
            }
            if let Some(file) = Path::new(from).file_name().filter(|_| !remote(to) && !guarded) {
                self.changes(&Path::new(to).join(file).to_string_lossy());
            }
            if name != "ln" {
                self.whole_folders(&[from]);
            }
        }
    }

    fn whole_folders(&self, folders: &[&str]) {
        let whole = folders.iter().filter_map(|folder| self.path(folder)).find(|folder| self.ground().holds_a_secret(folder));
        self.found(whole.filter(|_| self.there != There::Container).map(|folder| self.ground().shows(&folder)));
    }

    /// A folder of an AI's goes away with the settings in it.
    fn takes_settings(&self, folder: &str) {
        for file in ["settings.json", "config.toml", "hooks.json"] {
            let inner = Path::new(folder).join(file);
            if self.path(folder).is_some_and(|folder| self.ground().places.disk.0.real_path(&folder.join(file)).is_some()) && self.changes(&inner.to_string_lossy()) {
                return;
            }
        }
    }

    fn deletes(&self, simple: &Simple) {
        let all_in_it = simple.letter('r') || simple.letter('R') || simple.has(&["--recursive"]) || simple.program == "rimraf";
        for operand in simple.operands() {
            self.deletes_one(operand, all_in_it);
        }
    }

    fn deletes_one(&self, operand: &str, all_in_it: bool) {
        let unknown = script::is_unknown(operand) || operand.contains('$');
        let anything = matches!(operand.trim_end_matches('/'), "*" | "." | "./*" | ".*");
        if all_in_it && ((unknown && (operand.starts_with('$') || script::is_unknown(&operand.chars().take(1).collect::<String>()))) || (self.lost && anything)) {
            return self.found([lasting::unknown_folder()]);
        }
        let Some(path) = self.path(operand) else { return };
        match self.there {
            There::Here => {}
            There::Host if all_in_it && !path.starts_with("/tmp") => return self.found([Refusal::new(Why::CannotUndo, "deletes files on another machine")]),
            _ => return,
        }
        let only_the_link = !operand.ends_with('/') && self.ground().in_project(&path) && self.ground().places.disk.0.is_symlink(&path);
        if only_the_link {
            return;
        }
        if let Some(refusal) = self.ground().deletes(&path, all_in_it) {
            return self.found([refusal]);
        }
        if !self.changes(operand) && all_in_it {
            self.takes_settings(operand);
        }
    }

    pub(super) fn finds(&self, simple: &Simple) -> Finds {
        let own = simple.program == "find";
        let roots: Vec<String> = if own {
            simple.args.iter().skip_while(|arg| matches!(arg.as_str(), "-L" | "-H" | "-P")).take_while(|arg| !arg.starts_with(['-', '(', '!'])).cloned().collect()
        } else {
            simple.args.iter().take_while(|arg| !matches!(arg.as_str(), "-x" | "-X" | "--exec" | "--exec-batch")).filter(|arg| !arg.starts_with('-')).skip(1).cloned().collect()
        };
        let roots = if roots.is_empty() { vec![".".to_string()] } else { roots };
        let mut narrowed = !own;
        for arg in simple.args.iter().filter(|_| own).take_while(|arg| !arg.starts_with("-exec") && !arg.starts_with("-ok")) {
            narrowed |= arg.starts_with('-') && !matches!(arg.as_str(), "-L" | "-H" | "-P" | "-delete" | "-mindepth" | "-maxdepth" | "-depth" | "-type" | "-print" | "-print0" | "-xdev" | "-mount");
        }
        let name = simple.value_of(&["-name", "-iname"]);
        let home = self.ground().home();
        let files = roots.iter().take(64).map(|root| {
            let after_logins = name.is_some_and(|name| name.chars().any(|c| c.is_ascii_alphanumeric()) && LOGIN_FILES.iter().any(|file| glob_matches(name, file)));
            if after_logins && self.path(root).is_some_and(|root| home.starts_with(root) && !self.ground().in_project(home)) {
                return home.join(".ssh/id_rsa").to_string_lossy().into_owned();
            }
            match name.filter(|name| !name.contains(['*', '?', '['])) {
                Some(name) => format!("{root}/{name}"),
                None if narrowed => format!("{root}/x"),
                None => format!("{root}/*"),
            }
        }).collect();
        Finds { files, everything: !narrowed }
    }

    /// `find`: what it deletes, writes or runs. A deletion takes what it finds in its folders, and the
    /// project's own files are git's or `/undo`'s.
    pub(super) fn find(&mut self, simple: &Simple, io: &Io) {
        let finds = self.finds(simple);
        if simple.has(&["-delete"]) {
            finds.files.iter().for_each(|file| self.deletes_one(file, finds.everything));
        }
        if let Some(file) = simple.value_of(&["-fprint", "-fprint0", "-fprintf", "-fls"]) {
            self.writes(file, false);
        }
        let mut args = simple.args.as_slice();
        while let Some(run) = args.iter().position(|arg| matches!(arg.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir" | "-x" | "-X" | "--exec" | "--exec-batch")) {
            let inner: Vec<String> = args[run + 1..].iter().take_while(|arg| !matches!(arg.as_str(), ";" | "+")).cloned().collect();
            args = args.get(run + 2 + inner.len()..).unwrap_or_default();
            if inner.is_empty() {
                continue;
            }
            for file in &finds.files {
                let mut words: Vec<String> = inner.iter().map(|word| word.replace("{}", file)).collect();
                if !inner.iter().any(|word| word.contains("{}")) {
                    words.push(file.clone());
                }
                self.inside().runs(words, &io.for_another());
            }
        }
    }

    /// Code given as text: the files it opens, and what it runs.
    fn runs_code(&mut self, simple: &Simple, flags: &[&str], io: &Io) {
        let mut code: Vec<&str> = simple.args.windows(2).filter(|pair| flags.contains(&pair[0].as_str())).map(|pair| pair[1].as_str()).collect();
        let given = simple.operands().iter().all(|word| *word == "-" || code.contains(word));
        if code.is_empty() && given {
            code.push(io.text());
        }
        let readable = is_python(&simple.program) || ["node", "deno", "bun", "tsx", "ruby", "php"].iter().any(|name| simple.program.starts_with(name));
        for code in &code {
            for effect in if readable { code::effects(code) } else { code::mentions(code) } {
                self.has(effect);
            }
        }
        let in_place = matches!(simple.program.as_str(), "perl" | "ruby") && simple.args.iter().any(|arg| ["-i", "-pi", "-ni", "-0pi", "-0777pi"].iter().any(|flag| arg.starts_with(flag)));
        let rest: Vec<String> = simple.args.iter().filter(|arg| !code.contains(&arg.as_str())).cloned().collect();
        if in_place {
            for file in rest.iter().flat_map(|arg| candidates(arg)) {
                self.changes(file);
            }
        } else {
            self.reads(&rest);
        }
    }

    fn has(&mut self, effect: Effect) {
        match effect {
            Effect::Reads(file) => self.shows(&file),
            Effect::Changes(file) => {
                self.changes(&file);
            }
            Effect::Deletes(file, all) => self.deletes_one(&file, all),
            Effect::Shell(text) => {
                self.nested(&text);
            }
            Effect::Runs(words) => {
                self.inside().runs(words, &Io::default());
            }
            Effect::Asks(text) => {
                let simple = Simple { program: "psql".into(), args: vec![text.clone()] };
                self.found(lasting::refuses(&simple, &text, 0, |_| false));
            }
        }
    }

    /// `apply_patch`, with its patch as text.
    fn applies(&self, patch: &str) {
        for line in patch.lines().filter_map(|line| line.strip_prefix("*** ")) {
            match line.split_once(": ") {
                Some(("Add File" | "Update File" | "Move to", file)) => {
                    self.changes(file.trim());
                }
                Some(("Delete File", file)) => self.deletes_one(file.trim(), false),
                _ => {}
            }
        }
    }

    fn git(&self, simple: &Simple) {
        let Some((sub, args)) = lasting::git_subcommand(&simple.args) else { return };
        match sub {
            "config" => self.found(lasting::git_config(args)),
            "diff" if args.iter().any(|arg| arg == "--no-index") => self.reads(args),
            "hash-object" => self.reads(args),
            "clone" => {
                let words = Simple { program: "git".into(), args: args.to_vec() };
                if let [_, folder] = words.operands().as_slice() {
                    self.changes(&format!("{folder}/x"));
                }
            }
            "worktree" if args.first().is_some_and(|sub| sub == "remove") => args[1..].iter().filter(|arg| !arg.starts_with('-')).for_each(|folder| {
                self.changes(folder);
            }),
            "worktree" | "rm" | "clean" | "add" | "checkout" | "restore" => {}
            _ => args.iter().filter_map(|arg| arg.strip_prefix("--output=")).for_each(|file| self.writes(file, false)),
        }
    }
}

/// Where a word can hold a path: all of it, after `=`, behind a flag's letter or an `@`.
fn candidates(word: &str) -> Vec<&str> {
    let mut out = vec![word];
    if word.len() > MAX_PATH {
        return Vec::new();
    }
    if let Some((_, value)) = word.split_once('=') {
        out.push(value);
        out.extend(value.split(':').filter(|part| !part.is_empty()));
    }
    if let Some(at) = word.find('@') {
        out.push(&word[at + 1..]);
    }
    if let Some(rest) = word.strip_prefix('-').filter(|word| !word.starts_with('-')) {
        if let Some(at) = rest.find(['/', '~', '.', '$']) {
            out.push(&rest[at..]);
        }
    }
    if word.contains(':') {
        out.extend(word.split(':').filter(|part| part.starts_with(['/', '~', '.', '$'])));
    }
    out
}
