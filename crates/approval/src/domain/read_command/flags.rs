//! The flags a command may have to count as reading. A flag that is not listed is not known to
//! be harmless, and one that writes or runs something is left out on purpose.

use crate::domain::shell_words::Word;

/// What one program, or one git command, may be given.
#[derive(Clone, Copy)]
pub(super) struct Flags {
    /// Short flags without a value; they may stand in one cluster, with digits (`-n5`, `-20`).
    pub short: &'static str,
    /// Short flags with a value, glued or as the next word.
    pub short_value: &'static str,
    /// Long flags. `name` may be given a value with `=`, `name=` must be.
    pub long: &'static [&'static str],
    /// Long flags whose value may also be the next word.
    pub long_value: &'static [&'static str],
}

/// The words of a command whose flags are all known.
pub(super) struct Parsed<'a> {
    /// The flags' names, without dashes and values.
    pub flags: Vec<String>,
    pub operands: Vec<&'a Word>,
    /// The values that were words of their own or glued to a short flag, with the flag's name.
    pub values: Vec<(String, String)>,
}

impl Parsed<'_> {
    pub fn has(&self, names: &[&str]) -> bool {
        self.flags.iter().any(|flag| names.contains(&flag.as_str()))
    }

    /// The operands' texts.
    pub fn texts(&self) -> Vec<&str> {
        self.operands.iter().map(|word| word.text.as_str()).collect()
    }
}

impl Flags {
    /// `args` by these flags, or `None` when one is not known. Every word that starts with a dash
    /// has to be a known flag, also where a program would take it for a value or a file, so what
    /// this reads differently than the program does can never be a flag that was not looked at.
    /// For the same reason a wildcard may not stand where a file's name could become a flag.
    pub fn parse<'a>(&self, args: &'a [Word]) -> Option<Parsed<'a>> {
        let mut parsed = Parsed { flags: Vec::new(), operands: Vec::new(), values: Vec::new() };
        let mut args = args.iter();
        let mut flags_ended = false;
        while let Some(word) = args.next() {
            let text = word.text.as_str();
            let dashed = text.len() > 1 && text.starts_with('-');
            if word.glob && text.starts_with(['*', '?', '[', '-']) || flags_ended && dashed {
                return None;
            }
            if text == "--" {
                flags_ended = true;
            } else if !dashed {
                parsed.operands.push(word);
            } else if self.takes_next(text, &mut parsed.flags)? {
                let value = args.next().filter(|value| !value.glob && (!value.text.starts_with('-') || value.text == "-"))?;
                parsed.values.push((parsed.flags.last()?.clone(), value.text.clone()));
            } else if let Some(at) = text.find(|c| self.short_value.contains(c)).filter(|_| !text.starts_with("--")) {
                parsed.values.push((parsed.flags.last()?.clone(), text[at + 1..].to_string()));
            } else if let Some((_, value)) = text.split_once('=') {
                parsed.values.push((parsed.flags.last()?.clone(), value.to_string()));
            }
        }
        Some(parsed)
    }

    /// Note the names in the flag word `text`; whether its value is the next word.
    pub fn takes_next(&self, text: &str, names: &mut Vec<String>) -> Option<bool> {
        if let Some(long) = text.strip_prefix("--") {
            let (name, value) = long.split_once('=').map_or((long, None), |(name, value)| (name, Some(value)));
            let must_be_glued = |flag: &&str| flag.strip_suffix('=') == Some(name) && value.is_some();
            names.push(name.to_string());
            if self.long_value.contains(&name) {
                return Some(value.is_none());
            }
            return (self.long.contains(&name) || self.long.iter().any(must_be_glued)).then_some(false);
        }
        let mut rest = text[1..].chars();
        while let Some(letter) = rest.next() {
            names.push(letter.to_string());
            if self.short_value.contains(letter) {
                return Some(rest.as_str().is_empty());
            }
            if !self.short.contains(letter) && !letter.is_ascii_digit() {
                return None;
            }
        }
        Some(false)
    }
}

const NONE: Flags = Flags { short: "", short_value: "", long: &[], long_value: &[] };

pub(super) const RG: Flags = Flags {
    short: "niSswxlcvouUHNIFapqP0.",
    short_value: "egtTABCmMdj",
    long: &[
        "line-number", "no-line-number", "ignore-case", "smart-case", "case-sensitive", "word-regexp", "line-regexp", "files", "files-with-matches",
        "files-without-match", "count", "count-matches", "invert-match", "only-matching", "hidden", "no-hidden", "no-ignore", "no-ignore-vcs", "no-ignore-parent",
        "unrestricted", "multiline", "multiline-dotall", "heading", "no-heading", "column", "vimgrep", "json", "stats", "trim", "fixed-strings", "text", "pretty",
        "quiet", "with-filename", "no-filename", "pcre2", "null", "no-messages", "passthru", "crlf", "max-columns-preview", "type-list", "no-config",
    ],
    long_value: &[
        "regexp", "glob", "iglob", "type", "type-not", "max-count", "max-depth", "max-columns", "max-filesize", "after-context", "before-context", "context", "sort",
        "sortr", "color", "colors", "threads", "encoding",
    ],
};

/// The flags of `grep` that tell its pattern from its files. It writes nothing whatever it is
/// given, so an unknown one only means that every word is taken for a place.
pub(super) const GREP: Flags = Flags {
    short: "nirRlLcvowxHhsqEFGPaIzZbU",
    short_value: "ABCmdD",
    long: &[
        "line-number", "ignore-case", "recursive", "dereference-recursive", "files-with-matches", "files-without-match", "count", "invert-match", "only-matching",
        "word-regexp", "line-regexp", "with-filename", "no-filename", "no-messages", "quiet", "silent", "extended-regexp", "fixed-strings", "basic-regexp",
        "perl-regexp", "text", "null", "null-data", "color", "colour", "include=", "exclude=", "exclude-dir=",
    ],
    long_value: &["include", "exclude", "exclude-dir", "after-context", "before-context", "context", "max-count"],
};

pub(super) const FD: Flags = Flags {
    short: "HIusigFap01L",
    short_value: "teEdcj",
    long: &[
        "hidden", "no-hidden", "no-ignore", "no-ignore-vcs", "unrestricted", "full-path", "absolute-path", "glob", "regex", "fixed-strings", "ignore-case", "case-sensitive",
        "print0", "follow", "prune",
    ],
    long_value: &["type", "extension", "exclude", "max-depth", "min-depth", "exact-depth", "max-results", "changed-within", "changed-before", "size", "color", "and"],
};

pub(super) const SORT: Flags = Flags {
    short: "nrufbdghiMVszcCm",
    short_value: "ktS",
    long: &[
        "numeric-sort", "reverse", "unique", "ignore-case", "ignore-leading-blanks", "dictionary-order", "general-numeric-sort", "human-numeric-sort", "month-sort",
        "version-sort", "stable", "zero-terminated", "check", "merge", "key=", "field-separator=",
    ],
    long_value: &[],
};

pub(super) const UNIQ: Flags =
    Flags { short: "cduiDz", short_value: "fsw", long: &["count", "repeated", "unique", "ignore-case", "all-repeated", "skip-fields=", "skip-chars=", "check-chars="], long_value: &[] };

pub(super) const TREE: Flags = Flags {
    short: "adfisphugDCnASrtvUFlqNQ",
    short_value: "LIP",
    long: &["dirsfirst", "filesfirst", "noreport", "gitignore", "prune", "filelimit=", "charset=", "du", "sort=", "inodes", "device", "timefmt=", "matchdirs", "ignore-case"],
    long_value: &[],
};

pub(super) const FILE: Flags =
    Flags { short: "biLhkNr0", short_value: "F", long: &["brief", "mime", "mime-type", "mime-encoding", "dereference", "no-dereference", "keep-going"], long_value: &[] };

pub(super) const SED: Flags = Flags { short: "nEr", short_value: "e", long: &["quiet", "silent", "regexp-extended"], long_value: &["expression"] };
pub(super) const AWK: Flags = Flags { short: "", short_value: "Fv", ..NONE };
pub(super) const XARGS: Flags = Flags { short: "0rt", short_value: "nPIL", long: &["null", "no-run-if-empty"], long_value: &[] };
/// Filters in front of `xargs`: only what keeps, drops or orders whole lines.
pub(super) const GREP_LINES: Flags = Flags { short: "viEFwxP", ..NONE };
pub(super) const ORDERS_LINES: Flags = Flags { short: "nru", ..NONE };

/// `find`'s tests and actions that change nothing.
pub(super) const FIND: &[&str] = &[
    "-H", "-L", "-P", "-E", "-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex", "-regextype", "-type", "-xtype", "-maxdepth", "-mindepth", "-depth",
    "-not", "-a", "-o", "-and", "-or", "-size", "-empty", "-mtime", "-mmin", "-atime", "-amin", "-ctime", "-cmin", "-newer", "-newermt", "-daystart", "-perm", "-user", "-group",
    "-uid", "-gid", "-nouser", "-nogroup", "-links", "-inum", "-samefile", "-readable", "-writable", "-executable", "-xdev", "-mount", "-prune", "-quit", "-true", "-false",
    "-print", "-print0", "-printf", "-ls", "-follow",
];

/// What `git diff`, `log`, `show` and the commands beside them have in common.
const GIT_HISTORY: Flags = Flags {
    short: "puszwbRaMCDWEFPictmrhqgB",
    short_value: "nSGLUl",
    long: &[
        "oneline", "graph", "decorate", "no-decorate", "decorate-refs=", "all", "branches", "tags", "remotes", "exclude=", "glob=", "stat", "shortstat", "numstat", "dirstat",
        "name-only", "name-status", "summary", "patch", "no-patch", "raw", "patch-with-stat", "patch-with-raw", "compact-summary", "abbrev", "abbrev-commit", "no-abbrev",
        "no-abbrev-commit", "pretty", "format=", "date=", "relative-date", "all-match", "invert-grep", "regexp-ignore-case", "extended-regexp", "fixed-strings", "perl-regexp",
        "merges", "no-merges", "min-parents=", "max-parents=", "first-parent", "follow", "reverse", "topo-order", "date-order", "author-date-order", "walk-reflogs", "cached", "staged",
        "merge-base", "no-index", "color", "no-color", "color-words", "color-moved", "word-diff", "word-diff-regex=", "unified=", "ignore-all-space", "ignore-space-change",
        "ignore-space-at-eol", "ignore-blank-lines", "ignore-cr-at-eol", "minimal", "patience", "histogram", "diff-algorithm=", "find-renames", "find-copies", "find-copies-harder",
        "no-renames", "diff-filter=", "pickaxe-regex", "pickaxe-all", "function-context", "inter-hunk-context=", "exit-code", "quiet", "no-ext-diff", "no-textconv", "relative",
        "no-relative", "text", "full-index", "binary", "submodule", "ignore-submodules", "left-right", "cherry", "cherry-mark", "cherry-pick", "left-only", "right-only", "boundary",
        "full-history", "simplify-merges", "simplify-by-decoration", "ancestry-path", "notes", "no-notes", "source", "mailmap", "no-mailmap", "use-mailmap", "count", "objects",
        "parents", "children", "no-walk", "do-walk", "root", "no-commit-id", "cc", "no-prefix", "src-prefix=", "dst-prefix=", "check", "creation-factor=", "no-dual-color", "summary",
        "numbered", "email", "group=", "no-expand-tabs", "expand-tabs", "since=", "until=", "after=", "before=", "author=", "committer=", "grep=", "max-count=", "skip=",
    ],
    long_value: &["since", "until", "after", "before", "author", "committer", "grep", "max-count", "skip", "date", "diff-filter"],
};

/// Git's reading commands and what each may be given.
pub(super) const GIT: &[(&str, Flags)] = &[
    ("diff", GIT_HISTORY), ("log", GIT_HISTORY), ("show", GIT_HISTORY), ("whatchanged", GIT_HISTORY), ("reflog", GIT_HISTORY), ("stash", GIT_HISTORY), ("shortlog", Flags { short: "snec", short_value: "", ..GIT_HISTORY }),
    ("rev-list", GIT_HISTORY), ("diff-tree", GIT_HISTORY), ("diff-index", GIT_HISTORY), ("diff-files", GIT_HISTORY), ("range-diff", GIT_HISTORY),
    ("status", Flags { short: "sbvz", short_value: "", long: &["short", "branch", "porcelain", "long", "verbose", "untracked-files", "ignored", "ignore-submodules", "column", "no-column", "show-stash", "ahead-behind", "no-ahead-behind", "renames", "no-renames", "untracked-files="], long_value: &[] }),
    ("blame", Flags { short: "wCMptlsfneb", short_value: "L", long: &["porcelain", "line-porcelain", "date=", "since=", "abbrev=", "show-email", "show-name", "show-number", "root", "first-parent", "ignore-rev="], long_value: &[] }),
    ("annotate", Flags { short: "wCMptlsfne", short_value: "L", ..NONE }),
    ("ls-files", Flags { short: "cdmoistuvkz", short_value: "x", long: &["cached", "deleted", "modified", "others", "ignored", "stage", "unmerged", "killed", "exclude-standard", "exclude=", "full-name", "error-unmatch", "directory", "no-empty-directory", "eol", "abbrev", "recurse-submodules", "deduplicate"], long_value: &[] }),
    ("ls-tree", Flags { short: "rdtlz", short_value: "", long: &["name-only", "name-status", "full-name", "full-tree", "long", "abbrev", "object-only"], long_value: &[] }),
    ("rev-parse", Flags { short: "q", short_value: "", long: &["abbrev-ref", "show-toplevel", "short", "verify", "quiet", "git-dir", "absolute-git-dir", "git-common-dir", "git-path", "is-inside-work-tree", "is-inside-git-dir", "is-bare-repository", "is-shallow-repository", "show-prefix", "show-cdup", "show-superproject-working-tree", "symbolic-full-name", "symbolic", "all", "branches", "tags", "remotes", "end-of-options"], long_value: &[] }),
    ("describe", Flags { short: "", short_value: "", long: &["tags", "all", "always", "dirty", "abbrev=", "long", "match=", "exclude=", "contains", "exact-match", "candidates=", "first-parent", "broken"], long_value: &[] }),
    ("cat-file", Flags { short: "ptse", ..NONE }),
    ("show-ref", Flags { short: "dsq", short_value: "", long: &["head", "heads", "branches", "tags", "verify", "exists", "hash", "abbrev", "dereference", "quiet"], long_value: &[] }),
    ("for-each-ref", Flags { short: "", short_value: "", long: &["format=", "sort=", "count=", "points-at=", "merged", "no-merged", "contains", "no-contains", "ignore-case", "exclude="], long_value: &[] }),
    ("merge-base", Flags { short: "a", short_value: "", long: &["all", "is-ancestor", "fork-point", "octopus", "independent"], long_value: &[] }),
    ("name-rev", Flags { short: "", short_value: "", long: &["tags", "name-only", "all", "always", "refs=", "exclude="], long_value: &[] }),
    ("grep", Flags { short: "niwlLcEFGPvhHopWqaIzr", short_value: "eABCm", long: &["line-number", "ignore-case", "word-regexp", "files-with-matches", "name-only", "files-without-match", "count", "fixed-strings", "extended-regexp", "basic-regexp", "perl-regexp", "only-matching", "cached", "untracked", "and", "or", "not", "all-match", "heading", "break", "show-function", "function-context", "max-depth=", "color", "no-color", "full-name", "exclude-standard", "context=", "after-context=", "before-context=", "quiet", "column", "invert-match", "text", "null", "recurse-submodules"], long_value: &[] }),
    ("check-ignore", Flags { short: "vnq", short_value: "", long: &["verbose", "quiet", "no-index", "non-matching"], long_value: &[] }),
    ("check-attr", Flags { short: "a", short_value: "", long: &["all", "cached"], long_value: &[] }),
    ("cherry", Flags { short: "v", short_value: "", long: &["abbrev", "verbose"], long_value: &[] }),
    ("count-objects", Flags { short: "vH", short_value: "", long: &["verbose", "human-readable"], long_value: &[] }),
    ("show-branch", Flags { short: "ar", short_value: "", long: &["all", "remotes", "current", "topo-order", "date-order", "sha1-name", "no-name", "list", "merge-base", "independent"], long_value: &[] }),
    ("branch", Flags { short: "arvilq", short_value: "", long: &["list", "merged", "no-merged", "contains", "no-contains", "points-at", "all", "remotes", "verbose", "show-current", "sort=", "format=", "column", "no-column", "color", "no-color", "ignore-case", "abbrev"], long_value: &[] }),
    ("tag", Flags { short: "nli", short_value: "", long: &["list", "merged", "no-merged", "contains", "no-contains", "points-at", "sort=", "format=", "column", "no-column", "color", "ignore-case"], long_value: &[] }),
    ("remote", Flags { short: "vn", short_value: "", long: &["verbose", "push", "all"], long_value: &[] }),
    ("worktree", Flags { short: "vz", short_value: "", long: &["porcelain", "verbose"], long_value: &[] }),
    ("submodule", Flags { short: "", short_value: "", long: &["recursive", "cached", "quiet"], long_value: &[] }),
    ("symbolic-ref", Flags { short: "q", short_value: "", long: &["short", "quiet"], long_value: &[] }),
    ("config", Flags { short: "lz", short_value: "", long: &["get", "get-all", "get-regexp", "get-urlmatch", "list", "show-origin", "show-scope", "global", "local", "system", "worktree", "name-only", "null", "type=", "default=", "all", "regexp"], long_value: &[] }),
    ("ls-remote", Flags { short: "qht", short_value: "", long: &["heads", "branches", "tags", "refs", "symref", "get-url", "exit-code", "quiet", "sort="], long_value: &[] }),
];

/// `git diff` with these prints file names and nothing else.
pub(super) const GIT_DIFF_NAMES: Flags = Flags { short: "z", short_value: "", long: &["name-only", "cached", "staged", "diff-filter=", "relative", "merge-base"], long_value: &[] };

const GH: Flags = Flags {
    short: "cR", short_value: "qsLAlHBSjb",
    long: &["comments", "name-only", "patch", "log", "log-failed", "exit-status", "required", "verbose"],
    long_value: &["json", "jq", "repo", "state", "limit", "author", "assignee", "label", "head", "base", "search", "job", "branch", "workflow", "color", "template", "attempt"],
};
const NPM: Flags = Flags { short: "gal", short_value: "", long: &["json", "long", "all", "global", "depth=", "omit=", "include=", "workspaces", "parseable"], long_value: &["depth"] };
const DOCKER: Flags = Flags { short: "aqst", short_value: "n", long: &["all", "quiet", "no-trunc", "size", "timestamps", "format=", "filter=", "tail=", "since=", "until=", "latest"], long_value: &["format", "filter", "tail", "since", "until"] };
const KUBECTL: Flags = Flags { short: "Ap", short_value: "nolc", long: &["all-namespaces", "previous", "show-labels", "no-headers", "client", "namespace=", "output=", "selector=", "container=", "tail=", "since=", "sort-by="], long_value: &["namespace", "output", "selector", "container", "tail", "since"] };
const PIP: Flags = Flags { short: "ovf", short_value: "", long: &["outdated", "user", "format=", "verbose", "files", "not-required", "local"], long_value: &[] };

/// Commands that report on a registry, a service or this machine: `(program, commands, flags)`.
/// The first words after the program have to be one of the commands.
pub(super) const SERVICES: &[(&str, &[&str], Flags)] = &[
    ("gh", &["pr view", "pr list", "pr diff", "pr checks", "pr status", "issue view", "issue list", "issue status", "run view", "run list", "release view", "release list", "repo view", "repo list", "workflow view", "workflow list"], GH),
    ("npm", &["ls", "list", "ll", "outdated", "view", "why", "explain"], NPM),
    ("docker", &["ps", "images", "logs", "inspect", "version", "info"], DOCKER),
    ("podman", &["ps", "images", "logs", "inspect", "version", "info"], DOCKER),
    ("kubectl", &["get", "describe", "logs", "version", "top"], KUBECTL),
    ("pip", &["list", "show", "freeze", "check"], PIP),
    ("pip3", &["list", "show", "freeze", "check"], PIP),
];

/// How each program is asked for its version, when that is all it does.
pub(super) const VERSIONS: &[(&str, &[&str])] = &[
    ("node", &["--version", "-v"]), ("npm", &["--version", "-v"]), ("bun", &["--version", "-v"]), ("deno", &["--version", "-V"]), ("php", &["--version", "-v"]),
    ("python", &["--version", "-V"]), ("python3", &["--version", "-V"]), ("pip", &["--version", "-V"]), ("pip3", &["--version", "-V"]), ("ruby", &["--version"]),
    ("git", &["--version", "version"]), ("gh", &["--version"]), ("jq", &["--version"]), ("rg", &["--version", "-V"]), ("docker", &["--version", "-v"]),
    ("gcc", &["--version"]), ("clang", &["--version"]), ("cmake", &["--version"]), ("make", &["--version"]), ("uv", &["--version"]),
];

/// The same for programs that may fetch or run the version the project names.
pub(super) const TOOLCHAINS: &[(&str, &[&str])] = &[("rustc", &["--version", "-V", "-vV"]), ("cargo", &["--version", "-V"]), ("go", &["version"])];
