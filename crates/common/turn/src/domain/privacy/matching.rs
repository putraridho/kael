//! Checking a prompt against the rules: which providers each rule refuses, and why.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::verdict::Verdict;
use super::{locality, Locality, Policy, Rule, Scope};
use kael_session::domain::files_seen::{FilesSeen, ANY_PATH};
use kael_shared::domain::glob_meet::can_be_covered;
use kael_shared::domain::path_text::{glob_matches, mentioned_paths, relative};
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
            let Some(hit) = paths.iter().find(|p| glob_matches(rule.glob(), p)) else { continue };
            for provider in rule.refuses() {
                denials.entry(provider).or_insert_with(|| format!("{hit} is covered by `{}`", rule_text(rule)));
            }
        }
        Verdict::new(self.local_only, denials)
    }

    /// Who may get a conversation whose turns had to do with `files`, by the provider that ran
    /// them. What nobody can tell of a turn holds back every provider but the one that ran it, and
    /// that one too when a rule covers what the names of the files were to look like.
    pub fn check_files(&self, root: &Path, files: &BTreeMap<ProviderId, FilesSeen>, home: Option<&str>) -> Verdict {
        let mut denials: BTreeMap<ProviderId, String> = BTreeMap::new();
        let mut paths: BTreeSet<String> = BTreeSet::new();
        for path in files.values().flat_map(FilesSeen::named) {
            paths.insert(relative(root, path, home));
            paths.extend(mentioned_paths(root, path, home));
        }
        for rule in &self.rules {
            if let Some(hit) = paths.iter().find(|path| glob_matches(rule.glob(), path)) {
                for provider in rule.refuses() {
                    denials.entry(provider).or_insert_with(|| format!("a turn of this chat had to do with {hit}, which is covered by `{}`", rule_text(rule)));
                }
            }
        }
        for (ran, files) in files {
            for (path, by) in files.untold() {
                let path = relative(root, path, home);
                for rule in self.rules.iter().filter(|rule| can_be_covered(rule.glob(), &path)) {
                    for provider in rule.refuses().filter(|provider| provider != ran || !path.contains(ANY_PATH)) {
                        denials.entry(provider).or_insert_with(|| format!("nobody can tell which files a turn of this chat read (`{by}`), and `{}` may cover one", rule_text(rule)));
                    }
                }
            }
        }
        Verdict::new(self.local_only, denials)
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
