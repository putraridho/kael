//! Checking a prompt against the rules: which providers each rule refuses, and why.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::verdict::Verdict;
use super::{locality, Locality, Policy, Rule, Scope};
use kael_session::domain::files_seen::FilesSeen;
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
    /// ran it. Where nobody can see what a turn read, it can be a file of any rule, which holds back
    /// every provider but the one that ran it and has it already; unless the person allowed that.
    pub fn check_files<'a>(&self, root: &Path, files: impl IntoIterator<Item = (Option<ProviderId>, &'a FilesSeen)>, unseen_allowed: bool, home: Option<&str>) -> Verdict {
        let mut denials: BTreeMap<ProviderId, String> = BTreeMap::new();
        let mut unseen: BTreeMap<ProviderId, String> = BTreeMap::new();
        let rules: Vec<Glob> = self.rules.iter().map(|rule| Glob::of(rule, root, home)).collect();
        for (ran, files) in files {
            for path in files.named().map(|name| relative(root, name, home)) {
                for (rule, provider) in rules.iter().filter(|rule| rule.covers(&path)).flat_map(|rule| rule.rule.refuses().map(move |provider| (rule, provider))) {
                    denials.entry(provider).or_insert_with(|| format!("this chat read {path}, which is covered by `{}`", rule_text(rule.rule)));
                }
            }
            let Some(by) = files.unseen_by().filter(|_| !unseen_allowed) else { continue };
            for (rule, provider) in self.rules.iter().flat_map(|rule| rule.refuses().map(move |provider| (rule, provider))).filter(|(_, provider)| Some(*provider) != ran) {
                unseen.entry(provider).or_insert_with(|| format!("nobody can see which files this chat read with {}, and `{}` may cover one; /privacy allow-chat on lets it go all the same", shown(by), rule_text(rule)));
            }
        }
        unseen.into_iter().for_each(|(provider, why)| _ = denials.entry(provider).or_insert(why));
        Verdict::new(self.local_only, denials)
    }
}

/// A tool by its name, or what else it was, which stands in parentheses.
fn shown(by: &str) -> String {
    by.strip_prefix('(').and_then(|by| by.strip_suffix(')')).map_or_else(|| format!("`{by}`"), String::from)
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
}

impl<'a> Glob<'a> {
    fn of(rule: &'a Rule, root: &Path, home: Option<&str>) -> Self {
        let glob = relative_glob(root, rule.glob(), home);
        let root = root.to_string_lossy().trim_matches('/').to_string();
        let names_a_place = glob.contains('/') && !glob.ends_with('/') && !glob.rsplit('/').next().unwrap_or_default().contains(['*', '?']);
        let below = names_a_place.then(|| format!("{glob}/**"));
        let begins_above = ["~", "/", "../"].iter().any(|start| rule.glob().starts_with(start)) && !root.is_empty();
        Self { rule, glob, below, root, begins_above }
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
}

/// Where Claude Code puts a copy of the project that an agent works in.
const WORKTREES: &str = ".claude/worktrees/";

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
