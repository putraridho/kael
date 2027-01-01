//! Checking a prompt against the rules: which providers each rule refuses, and why.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::verdict::Verdict;
use super::{locality, Locality, Policy, Rule, Scope};
use kael_session::domain::files_seen::{shown, FilesSeen, ANY_PATH};
use kael_shared::domain::glob_meet::can_be_covered;
use kael_shared::domain::path_text::{from_the_top, glob_matches, mentioned_paths, relative, relative_glob};
use kael_shared::ProviderId;

impl Scope {
    fn covers(&self, provider: ProviderId) -> bool {
        match self {
            Self::AllCloud => locality(provider) == Locality::Cloud,
            Self::Providers(list) => list.contains(&provider),
        }
    }
}

impl Rule {
    fn glob(&self) -> &str {
        match self {
            Self::Block { glob, .. } | Self::Only { glob, .. } => glob,
        }
    }

    /// The providers that get nothing of what the rule covers.
    fn refuses(&self) -> impl Iterator<Item = ProviderId> + '_ {
        kael_shared::ALL_PROVIDERS.into_iter().filter(move |provider| match self {
            Self::Block { scope, .. } => scope.covers(*provider),
            Self::Only { providers, .. } => !providers.contains(provider),
        })
    }
}

impl Policy {
    /// What this prompt (and these attached files) may be sent to.
    pub fn check(&self, root: &Path, prompt: &str, attached: &[PathBuf], home: Option<&str>) -> Verdict {
        let mut paths = mentioned_paths(root, prompt, home);
        paths.extend(attached.iter().map(|p| relative(root, &p.to_string_lossy(), home)));
        let mut denials: BTreeMap<ProviderId, String> = BTreeMap::new();
        for rule in &self.rules {
            let glob = Glob::of(rule, root, home);
            let hit = if glob.covers_all() { "this project" } else if let Some(hit) = paths.iter().find(|path| glob.covers(path)) { hit } else { continue };
            for provider in rule.refuses() {
                denials.entry(provider).or_insert_with(|| format!("{hit} is covered by `{}`", rule_text(rule)));
            }
        }
        Verdict::new(self.local_only, denials)
    }

    /// Who may get a conversation whose turns had to do with `files`, each with the provider that
    /// ran it. What nobody can tell of a turn holds back every provider but the one that ran it, and
    /// that one too when the files look like ones of a folder that a rule is on: `cat s*/prod.yml`.
    pub fn check_files<'a>(&self, root: &Path, files: impl IntoIterator<Item = (Option<ProviderId>, &'a FilesSeen)>, home: Option<&str>) -> Verdict {
        let mut denials: BTreeMap<ProviderId, String> = BTreeMap::new();
        let rules: Vec<Glob> = self.rules.iter().map(|rule| Glob::of(rule, root, home)).collect();
        let mut is_found = vec![false; rules.len()];
        for (ran, files) in files {
            for name in files.named() {
                let lower = name.to_ascii_lowercase();
                for (rule, is_found) in rules.iter().zip(&mut is_found).filter(|(rule, is_found)| !**is_found && rule.may_match(&lower)) {
                    let Some(hit) = std::iter::once(relative(root, name, home)).chain(mentioned_paths(root, name, home)).find(|path| rule.covers(path)) else { continue };
                    *is_found = true;
                    for provider in rule.rule.refuses() {
                        denials.entry(provider).or_insert_with(|| format!("a turn of this chat names {hit}, which is covered by `{}`", rule_text(rule.rule)));
                    }
                }
            }
            for (path, by) in files.untold() {
                let path_in_project = relative(root, path, home);
                for rule in rules.iter().filter(|rule| rule.can_cover(&path_in_project) || rule.can_cover_from_above(path, home)) {
                    for provider in rule.rule.refuses().filter(|provider| Some(*provider) != ran || rule.is_meant_by(&path_in_project)) {
                        denials.entry(provider).or_insert_with(|| format!("nobody can tell which files a turn of this chat read ({}), and `{}` may cover one", shown(by), rule_text(rule.rule)));
                    }
                }
            }
        }
        Verdict::new(self.local_only, denials)
    }
}

/// A rule while many paths are checked against it.
struct Glob<'a> {
    rule: &'a Rule,
    glob: Cow<'a, str>,
    /// The glob and, where it names one place, all that is below: a rule on `~/.ssh` is one on a
    /// folder.
    below: Option<String>,
    /// The project, without the first `/`.
    root: String,
    /// The rule says itself where it begins, which can be above the project: `~/work/**`.
    begins_above: bool,
    /// A piece of text that every path it covers has, in small letters; empty when there is none.
    piece: String,
}

impl<'a> Glob<'a> {
    fn of(rule: &'a Rule, root: &Path, home: Option<&str>) -> Self {
        let glob = relative_glob(root, rule.glob(), home);
        let root = root.to_string_lossy().trim_matches('/').to_string();
        let names_a_place = glob.contains('/') && !glob.ends_with('/') && !glob.rsplit('/').next().unwrap_or_default().contains(['*', '?']);
        let below = names_a_place.then(|| format!("{glob}/**"));
        let begins_above = ["~", "/", "../"].iter().any(|start| rule.glob().starts_with(start)) && !root.is_empty();
        let piece = glob.split(['*', '?', '/']).filter(|piece| piece.is_ascii()).max_by_key(|piece| piece.len()).unwrap_or_default().to_ascii_lowercase();
        Self { rule, piece: if begins_above && glob_reaches(&glob, &root) { String::new() } else { piece }, glob, below, root, begins_above }
    }

    /// Whether every file of the project is under the rule.
    fn covers_all(&self) -> bool {
        self.begins_above && ["\u{1}", "\u{1}/\u{1}"].iter().all(|any| self.covers(any))
    }

    /// `path` is as [`relative`] writes it.
    fn covers(&self, path: &str) -> bool {
        let is_covered = |path: &str| glob_matches(&self.glob, path) || self.below.as_ref().is_some_and(|below| glob_matches(below, path));
        is_covered(path) || (self.begins_above && is_covered(&from_the_top(Path::new(&self.root), path))) || self.below_the_repository(path).is_some_and(is_covered)
    }

    /// git writes paths from the top of the repository, which can be above the project:
    /// `ops/live/a` in a project `ops`.
    fn below_the_repository<'p>(&self, path: &'p str) -> Option<&'p str> {
        let mut ends = path.rmatch_indices('/').map(|(at, _)| at).filter(|at| self.root.ends_with(&path[..*at]) && (self.root.len() == *at || self.root[..self.root.len() - at].ends_with('/')));
        ends.next().map(|at| &path[at + 1..]).or_else(|| path.split_once(WORKTREES)?.1.split_once('/').map(|(_, path)| path))
    }

    /// `false` when `name`, in small letters, can't be covered. A `~` stands for a longer path, and
    /// an accent of its own is no part of the letter that the rule has.
    fn may_match(&self, name: &str) -> bool {
        name.contains(self.piece.as_str()) || name.contains('~') || name.contains("..") || !name.is_ascii()
    }

    /// Whether a file that `path` stands for can be one of the rule's.
    fn can_cover(&self, path: &str) -> bool {
        can_be_covered(&self.glob, path) || self.below.as_ref().is_some_and(|below| can_be_covered(below, path)) || (self.begins_above && can_be_covered(&self.glob, &from_the_top(Path::new(&self.root), path)))
    }

    /// Whether `path`, of which only the shell knew a part, points at the rule's files. `docs/*` does
    /// not point at `*.pem`, though there can be one.
    fn is_meant_by(&self, path: &str) -> bool {
        let is_on_a_folder = !self.glob.starts_with("**") && self.glob.contains('/');
        self.covers(path) || (is_on_a_folder && !path.contains(ANY_PATH))
    }

    /// Whether `path` begins above the project and can lead into it: `/work/*/secrets/a`.
    fn can_cover_from_above(&self, path: &str, home: Option<&str>) -> bool {
        let whole = match path.starts_with("..") {
            true => format!("/{}/{path}", self.root),
            false => path.to_string(),
        };
        let begins_above = whole.starts_with(['/', '~']) && self.glob.contains('/');
        begins_above && can_be_covered(&format!("{}/{}", self.root, self.glob), &relative(Path::new(""), &whole, home))
    }
}

/// Where Claude Code puts a copy of the project that an agent works in.
const WORKTREES: &str = ".claude/worktrees/";

/// Whether `glob`, written from the top of the disk, can cover something in `root`.
fn glob_reaches(glob: &str, root: &str) -> bool {
    can_be_covered(glob, &format!("{root}/**"))
}

fn rule_text(rule: &Rule) -> String {
    match rule {
        Rule::Block { glob, scope } => format!("block {glob} from {}", scope_text(scope)),
        Rule::Only { glob, providers } => format!("only {} for {glob}", names(providers)),
    }
}

fn scope_text(scope: &Scope) -> String {
    match scope {
        Scope::AllCloud => "all".into(),
        Scope::Providers(p) => names(p),
    }
}

fn names(providers: &[ProviderId]) -> String {
    providers.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(",")
}
