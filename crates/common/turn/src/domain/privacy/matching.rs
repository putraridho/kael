//! Checking a prompt against the rules: which providers each rule refuses, and why.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::verdict::Verdict;
use super::{locality, Locality, Policy, Rule, Scope};
use kael_session::domain::files_seen::{FilesSeen, ANY_PATH};
use kael_shared::domain::glob_meet::can_be_covered;
use kael_shared::domain::path_text::{glob_matches, mentioned_paths, relative, relative_glob};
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
            let glob = relative_glob(root, rule.glob(), home);
            let Some(hit) = paths.iter().find(|p| glob_matches(&glob, p)) else { continue };
            for provider in rule.refuses() {
                denials.entry(provider).or_insert_with(|| format!("{hit} is covered by `{}`", rule_text(rule)));
            }
        }
        Verdict::new(self.local_only, denials)
    }

    /// Who may get a conversation whose turns had to do with `files`, each with the provider that
    /// ran it. What nobody can tell of a turn holds back every provider but the one that ran it, and
    /// that one too when a rule covers what the names of the files were to look like.
    pub fn check_files<'a>(&self, root: &Path, files: impl IntoIterator<Item = (Option<ProviderId>, &'a FilesSeen)>, home: Option<&str>) -> Verdict {
        let mut denials: BTreeMap<ProviderId, String> = BTreeMap::new();
        let rules: Vec<Glob> = self.rules.iter().map(|rule| Glob::of(rule, root, home)).collect();
        let mut is_found = vec![false; rules.len()];
        for (ran, files) in files {
            for name in files.named() {
                let lower = name.to_ascii_lowercase();
                for (rule, is_found) in rules.iter().zip(&mut is_found).filter(|(rule, is_found)| !**is_found && rule.may_match(&lower)) {
                    let Some(hit) = std::iter::once(relative(root, name, home)).chain(mentioned_paths(root, name, home)).find(|path| glob_matches(&rule.glob, path)) else { continue };
                    *is_found = true;
                    for provider in rule.rule.refuses() {
                        denials.entry(provider).or_insert_with(|| format!("a turn of this chat names {hit}, which is covered by `{}`", rule_text(rule.rule)));
                    }
                }
            }
            for (path, by) in files.untold() {
                let path_in_project = relative(root, path, home);
                for rule in rules.iter().filter(|rule| can_be_covered(&rule.glob, &path_in_project) || rule.can_cover_from_above(root, path, home)) {
                    for provider in rule.rule.refuses().filter(|provider| Some(*provider) != ran || !path_in_project.contains(ANY_PATH)) {
                        denials.entry(provider).or_insert_with(|| format!("nobody can tell which files a turn of this chat read (`{by}`), and `{}` may cover one", rule_text(rule.rule)));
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
    /// A piece of text that every path it covers has, in small letters; empty when there is none.
    piece: String,
}

impl<'a> Glob<'a> {
    fn of(rule: &'a Rule, root: &Path, home: Option<&str>) -> Self {
        let glob = relative_glob(root, rule.glob(), home);
        let piece = glob.split(['*', '?', '/']).filter(|piece| piece.is_ascii()).max_by_key(|piece| piece.len()).unwrap_or_default().to_ascii_lowercase();
        Self { rule, glob, piece }
    }

    /// `false` when `name`, in small letters, can't be covered. A `~` stands for a longer path, and
    /// an accent of its own is no part of the letter that the rule has.
    fn may_match(&self, name: &str) -> bool {
        name.contains(self.piece.as_str()) || name.contains('~') || !name.is_ascii()
    }

    /// Whether `path` begins above the project and can lead into it: `/work/*/secrets/a`.
    fn can_cover_from_above(&self, root: &Path, path: &str, home: Option<&str>) -> bool {
        let whole = match path.starts_with("..") {
            true => format!("{}/{path}", root.to_string_lossy()),
            false => path.to_string(),
        };
        let begins_above = whole.starts_with(['/', '~']) && self.glob.contains('/');
        begins_above && can_be_covered(&format!("{}/{}", root.to_string_lossy().trim_matches('/'), self.glob), &relative(Path::new(""), &whole, home))
    }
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
