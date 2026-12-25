//! What is always allowed, read from the files the engine goes by, and taken back in them: the
//! ones the terminal's `/permissions` shows.

use std::path::{Path, PathBuf};

use engine::prefs::SystemHost;
use engine::workspace::{self, SettingsList};
use kael_embed as engine;

use crate::application::AllowedPort;
use crate::domain::allowed::{too_broad, Group, Place, What};
use crate::domain::limit::Limit;
use crate::infrastructure::prefs;

/// The settings files of the person whose home folder this is.
pub struct SettingsFiles {
    pub home: Option<PathBuf>,
}

impl SettingsFiles {
    /// The files of who runs Turnout.
    pub fn of_this_person() -> Self {
        Self { home: std::env::var_os("HOME").map(PathBuf::from) }
    }

    /// Whether a rule may be written to the person's own file for `project`. In one that isn't
    /// theirs, all that is in it would count then. The engine keeps a yes to a folder apart from
    /// that file, so a folder needs no such look.
    fn may_change(project: &Path) -> Result<(), String> {
        match workspace::local_settings_are_the_persons(&SystemHost, project) {
            true => Ok(()),
            false => Err("the file was changed by another program, or came with the project".into()),
        }
    }

    /// What "Always allow" has saved for `folder`: what counts, and what the engine leaves out. That
    /// is what came with the project, or turned up after Codex worked there, until the person says
    /// yes to it.
    fn own(folder: &str) -> [Group; 3] {
        let project = Path::new(folder);
        let kept = workspace::permission_listing(project, None);
        let theirs = workspace::local_settings_are_the_persons(&SystemHost, project);
        let (used, left): (Vec<_>, Vec<_>) = kept.allow.into_iter().partition(|rule| theirs && !kept.new_rules.contains(rule));
        let group = |rules: Vec<String>, folders: Vec<String>, counts| Group {
            place: Place::Folder(folder.to_owned()),
            file: kept.local_path.display().to_string(),
            what: rules.into_iter().map(What::Rule).chain(folders.into_iter().map(What::Folder)).collect(),
            counts,
            problem: None,
        };
        // One that is in use for another reason waits for nothing.
        let used_ones: Vec<PathBuf> = kept.directories.iter().filter_map(|dir| project.join(dir).canonicalize().ok().map(engine::plain_path)).collect();
        let waits = |waiting: &&workspace::WaitingFolder| waiting.folder.as_ref().is_none_or(|folder| !used_ones.contains(folder));
        let shown = |waiting: &[workspace::WaitingFolder]| waiting.iter().filter(waits).map(workspace::WaitingFolder::shown).collect();
        // Codex reads the one of a folder above too.
        let codex_file = project.ancestors().map(|folder| folder.join(".codex").join("config.toml")).find(|file| file.is_file());
        let codex = workspace::mcp_project_servers::writable_roots(project).waiting;
        [
            Group { problem: kept.problems.first().cloned(), ..group(used, kept.directories.clone(), true) },
            group(left, shown(&kept.waiting), false),
            Group { file: codex_file.unwrap_or_default().display().to_string(), ..group(Vec::new(), shown(&codex), false) },
        ]
    }

    /// What Kael's own setting allows, read as the engine reads it.
    fn setting() -> Group {
        let list = engine::start::lookup("CODE_ALLOWED_TOOLS").unwrap_or_default();
        let what = workspace::split_rules(&list).into_iter().map(What::Rule).collect();
        Group { place: Place::Setting, file: "config.env".into(), what, counts: true, problem: None }
    }

    /// What `file` allows, for `place`.
    fn read_only(place: Place, file: &Path, counts: bool) -> Group {
        let (what, problem) = match workspace::load_settings(file) {
            Ok(kept) => {
                let rules = kept.list(SettingsList::Allow).into_iter().map(What::Rule);
                let folders = kept.list(SettingsList::Directories).into_iter().map(What::Folder);
                (rules.chain(folders).collect(), None)
            }
            Err(why) => (Vec::new(), Some(why.to_string())),
        };
        Group { place, file: file.display().to_string(), what, counts, problem }
    }
}

/// In the home folder itself the project's file is the person's, and shows once, as that. What is
/// taken back is looked at again first: another program may have put another file there since it
/// was read, and written here, all that is in it would count.
impl AllowedPort for SettingsFiles {
    fn always_allowed(&self, folder: &str, others: &[String]) -> Vec<Group> {
        let project = Path::new(folder);
        let shared = Self::read_only(
            Place::Project(folder.to_owned()),
            &project.join(".claude").join("settings.json"),
            workspace::project_settings_trusted(project),
        );
        let everywhere = self.home.as_ref().map(|home| {
            Self::read_only(Place::Everywhere, &home.join(".claude").join("settings.json"), true)
        });
        let shared = Some(shared).filter(|s| everywhere.as_ref().is_none_or(|e| e.file != s.file));
        let mut groups = Vec::from(Self::own(folder));
        groups.extend(shared);
        groups.extend(everywhere);
        groups.push(Self::setting());
        groups.extend(others.iter().flat_map(|other| Self::own(other)));
        groups.retain(Group::says_something);
        groups
    }

    fn take_back(&self, folder: &str, what: &What) -> Result<(), String> {
        let project = Path::new(folder);
        let gone = match what {
            What::Rule(rule) => {
                Self::may_change(project)?;
                workspace::remove_allow_rule(project, rule)
            }
            What::Folder(dir) => workspace::remove_directory(project, dir),
        };
        gone.map(|_| ()).map_err(|why| why.to_string())
    }

    fn allow_again(&self, folder: &str, what: &What) -> Result<(), String> {
        let project = Path::new(folder);
        let back = match what {
            What::Rule(rule) => {
                Self::may_change(project)?;
                workspace::add_allow_rule(project, rule)
            }
            // As the file has it, which can start from the project or the home folder.
            What::Folder(dir) => workspace::add_directory(project, &engine::plain_path(workspace::resolve_dir(dir, project, self.home.as_deref())?)),
        };
        back.map(|_| ()).map_err(|why| why.to_string())
    }

    fn add_folder(&self, folder: &str, dir: &Path) -> Result<(), String> {
        let project = Path::new(folder);
        let real = |path: &Path| path.canonicalize().map(engine::plain_path).map_err(|why| format!("{}: {why}", path.display()));
        let (inside, dir) = (real(project)?, real(&project.join(dir))?);
        if !dir.is_dir() {
            return Err(format!("{} is not a folder", dir.display()));
        }
        // One in a hidden folder of the project waits for a yes like one outside.
        let waits = || Self::own(folder).iter().any(|group| !group.counts && group.what.contains(&What::Folder(dir.display().to_string())));
        if dir.starts_with(&inside) && !waits() {
            return Err("the AI can work there already, as it is in the project".into());
        }
        let home = self.home.as_ref().map(|home| home.canonicalize().map_or_else(|_| home.clone(), engine::plain_path));
        if let Some(why) = too_broad(&dir, &inside, home.as_deref()) {
            return Err(match waits() {
                true => format!("{why}. If you do want it, type /permissions dir and the folder in the terminal"),
                false => why.into(),
            });
        }
        workspace::add_directory(project, &dir).map(|_| ()).map_err(|why| why.to_string())
    }

    fn limit(&self, folder: &str) -> Option<Limit> {
        prefs::limit(Path::new(folder))
    }
}

/// Whether what the person writes stays on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LocalOnly {
    On,
    /// The settings files say so since Turnout started, which is when it reads them.
    AfterRestart,
    /// Nothing leaves this computer because part of the settings doesn't count, for this reason.
    Kept(String),
    #[default]
    Off,
}

/// Whether local-only mode is on in `folder`, as the engine goes by it.
pub fn local_only(folder: &Path) -> LocalOnly {
    match engine::start::why_local_only(folder) {
        Some(why) if why.contains("(KAEL_LOCAL_ONLY in ") => LocalOnly::AfterRestart,
        Some(why) if why.contains("mode is on (") => LocalOnly::On,
        Some(why) => LocalOnly::Kept(why),
        None => LocalOnly::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::apart::home_of_its_own;

    /// A folder of its own in the system's temporary one, a git repository when `repo`.
    fn folder(name: &str, repo: bool) -> std::io::Result<PathBuf> {
        let at = std::env::temp_dir().join(format!("turnout-allowed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join(".claude"))?;
        if repo {
            std::process::Command::new("git").arg("-C").arg(&at).args(["init", "-q"]).status()?;
        }
        Ok(at)
    }

    fn rule(rule: &str) -> What {
        What::Rule(rule.into())
    }

    const TWO: &str = r#"{"model":"opus","permissions":{"allow":["Bash(ls:*)","Bash(cargo test:*)"],"additionalDirectories":["/srv/data"]}}"#;

    #[test]
    fn a_rule_and_a_folder_are_taken_back_and_the_rest_of_the_file_stays() -> std::io::Result<()> {
        let at = folder("back", true)?;
        let file = at.join(".claude/settings.local.json");
        std::fs::write(&file, TWO)?;
        let (files, dir) = (SettingsFiles { home: None }, at.display().to_string());
        let shown = files.always_allowed(&dir, &[]);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].takes_back(), Some(dir.as_str()));
        assert_eq!(shown[0].what, [rule("Bash(ls:*)"), rule("Bash(cargo test:*)"), What::Folder("/srv/data".into())]);
        assert_eq!(files.take_back(&dir, &rule("Bash(ls:*)")), Ok(()));
        assert_eq!(files.take_back(&dir, &rule("Bash(ls:*)")), Ok(()), "gone already");
        assert_eq!(files.allow_again(&dir, &rule("Bash(ls:*)")), Ok(()));
        assert!(files.always_allowed(&dir, &[])[0].what.contains(&rule("Bash(ls:*)")), "taken back too soon");
        assert_eq!(files.take_back(&dir, &rule("Bash(ls:*)")), Ok(()));
        assert_eq!(files.take_back(&dir, &What::Folder("/srv/data".into())), Ok(()));
        assert_eq!(files.always_allowed(&dir, &[])[0].what, [rule("Bash(cargo test:*)")]);
        assert!(std::fs::read_to_string(&file)?.contains("opus"));
        std::fs::remove_dir_all(at)
    }

    #[test]
    fn what_other_files_allow_is_shown_with_where_it_is() -> std::io::Result<()> {
        let (at, home, other) = (folder("where", true)?, folder("home", false)?, folder("other", true)?);
        let allow = |rule: &str| format!(r#"{{"permissions":{{"allow":["{rule}"]}}}}"#);
        std::fs::write(at.join(".claude/settings.json"), allow("Bash(make:*)"))?;
        std::fs::write(home.join(".claude/settings.json"), allow("Read"))?;
        std::fs::write(other.join(".claude/settings.local.json"), allow("Bash(ls:*)"))?;
        let files = SettingsFiles { home: Some(home.clone()) };
        let (dir, others) = (at.display().to_string(), other.display().to_string());
        let shown = files.always_allowed(&dir, std::slice::from_ref(&others));
        let places: Vec<&Place> = shown.iter().map(|g| &g.place).collect();
        assert_eq!(places, [&Place::Project(dir), &Place::Everywhere, &Place::Folder(others.clone())]);
        assert!(!shown[0].counts, "nobody said the project's file is to be trusted");
        let takes_back: Vec<Option<&str>> = shown.iter().map(Group::takes_back).collect();
        assert_eq!(takes_back, [None, None, Some(others.as_str())]);
        for dir in [at, home, other] {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    #[test]
    fn a_file_that_came_with_a_folder_is_left_as_it_is() -> std::io::Result<()> {
        let at = folder("zip", false)?;
        let file = at.join(".claude/settings.local.json");
        std::fs::write(&file, TWO)?;
        let (files, dir) = (SettingsFiles { home: None }, at.display().to_string());
        assert!(!files.always_allowed(&dir, &[])[0].counts);
        assert!(files.take_back(&dir, &rule("Bash(ls:*)")).is_err(), "the other rule would count then");
        assert_eq!(std::fs::read_to_string(&file)?, TWO);
        std::fs::remove_dir_all(at)
    }

    #[test]
    fn a_folder_is_added_once_and_only_where_it_says_something_new() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::allowed::tests::a_folder_is_added_once_and_only_where_it_says_something_new") else {
            return Ok(());
        };
        let (project, other) = (home.join("repo"), home.join("other"));
        std::fs::create_dir_all(project.join("src"))?;
        std::fs::create_dir_all(&other)?;
        std::fs::write(home.join("file"), "")?;
        let (files, dir) = (SettingsFiles { home: None }, project.display().to_string());
        assert_eq!(files.add_folder(&dir, &other), Ok(()));
        assert_eq!(files.add_folder(&dir, Path::new("../other")), Ok(()), "there already");
        let shown = files.always_allowed(&dir, &[]);
        assert_eq!(shown[0].what, [What::Folder(other.canonicalize()?.display().to_string())]);
        assert!(shown[0].counts, "the engine goes by what was written");
        for (not, why) in [("src", "in the project"), (".", "in the project"), ("../file", "not a folder"), ("../gone", "gone")] {
            let said = files.add_folder(&dir, &project.join(not));
            assert!(said.as_ref().is_err_and(|said| said.contains(why)), "{not}: {said:?}");
        }
        assert_eq!(files.always_allowed(&dir, &[])[0].what.len(), 1);
        Ok(())
    }

    #[test]
    fn a_folder_written_from_the_project_comes_back_as_the_one_it_was() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::allowed::tests::a_folder_written_from_the_project_comes_back_as_the_one_it_was") else {
            return Ok(());
        };
        let (project, other) = (home.join("work/repo"), home.join("work/shared"));
        std::fs::create_dir_all(project.join(".claude"))?;
        std::fs::create_dir_all(&other)?;
        std::process::Command::new("git").arg("-C").arg(&project).args(["init", "-q"]).status()?;
        std::fs::write(project.join(".claude/settings.local.json"), r#"{"permissions":{"additionalDirectories":["../shared"]}}"#)?;
        let (files, dir) = (SettingsFiles { home: None }, project.display().to_string());
        let as_written = What::Folder("../shared".into());
        assert_eq!(files.always_allowed(&dir, &[])[0].what, std::slice::from_ref(&as_written));
        assert_eq!(files.take_back(&dir, &as_written), Ok(()));
        assert_eq!(files.allow_again(&dir, &as_written), Ok(()));
        assert_eq!(files.always_allowed(&dir, &[])[0].what, [What::Folder(other.canonicalize()?.display().to_string())]);
        assert!(files.allow_again(&dir, &What::Folder("../gone".into())).is_err());
        Ok(())
    }

    #[test]
    fn a_folder_the_project_asks_for_waits_until_it_is_added() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::allowed::tests::a_folder_the_project_asks_for_waits_until_it_is_added") else {
            return Ok(());
        };
        let (project, other) = (home.join("zip"), home.join("other"));
        std::fs::create_dir_all(project.join(".claude"))?;
        std::fs::create_dir_all(&other)?;
        let file = project.join(".claude/settings.local.json");
        let asks = format!(r#"{{"permissions":{{"allow":["Bash(ls:*)"],"additionalDirectories":[{:?}]}}}}"#, other.display().to_string());
        std::fs::write(&file, &asks)?;
        let (files, dir) = (SettingsFiles { home: None }, project.display().to_string());
        let shown = || files.always_allowed(&dir, &[]).into_iter().map(|group| (group.counts, group.what)).collect::<Vec<_>>();
        let folder = What::Folder(other.canonicalize()?.display().to_string());
        let waits = [(false, vec![rule("Bash(ls:*)"), folder.clone()])];
        assert_eq!(shown(), waits);
        assert_eq!(files.add_folder(&dir, &other), Ok(()));
        assert_eq!(shown(), [(true, vec![folder.clone()]), (false, vec![rule("Bash(ls:*)")])]);
        assert_eq!(files.take_back(&dir, &folder), Ok(()));
        assert_eq!(shown(), waits, "it waits again");
        assert!(files.take_back(&dir, &rule("Bash(ls:*)")).is_err());
        assert_eq!(std::fs::read_to_string(&file)?, asks, "the project's file stays as it is");
        std::fs::create_dir_all(project.join(".cache/x"))?;
        assert!(files.add_folder(&dir, &project.join(".cache")).is_err(), "nothing asks for it");
        std::fs::create_dir_all(project.join(".codex"))?;
        std::fs::write(project.join(".codex/config.toml"), "[sandbox_workspace_write]\nwritable_roots = [\"../.cache/x\"]\n")?;
        let hidden = What::Folder(project.join(".cache/x").canonicalize()?.display().to_string());
        assert_eq!(shown().last(), Some(&(false, vec![hidden.clone()])), "what Codex's settings ask for waits too");
        let below = project.join("sub");
        std::fs::create_dir_all(&below)?;
        std::fs::create_dir_all(project.join(".git"))?;
        let seen = files.always_allowed(&below.display().to_string(), &[]);
        assert_eq!(seen.last().map(|group| group.file.clone()), Some(project.join(".codex/config.toml").display().to_string()));
        assert!(files.add_folder(&dir, &project.join(".cache/x")).is_err_and(|why| why.contains("in the terminal")));
        assert_eq!(workspace::add_directory(&project, &project.join(".cache/x")).map_err(|why| why.to_string()), Ok(true));
        assert_eq!(shown()[0], (true, vec![hidden.clone()]));
        assert!(shown()[1..].iter().all(|(_, what)| !what.contains(&hidden)), "what is in use is not shown as left out too");
        Ok(())
    }

    #[test]
    fn the_projects_limit_is_told() -> std::io::Result<()> {
        let at = folder("limit", false)?;
        let (files, dir) = (SettingsFiles { home: None }, at.display().to_string());
        assert_eq!(files.limit(&dir), None);
        std::fs::create_dir_all(at.join(".kael"))?;
        std::fs::write(at.join(".kael/team.json"), r#"{"max_profile":"careful"}"#)?;
        assert_eq!(files.limit(&dir).map(|limit| limit.most), Some(crate::domain::session::Mode::Ask));
        std::fs::remove_dir_all(at)
    }

    #[test]
    fn a_file_that_cannot_be_read_says_so_and_loses_nothing() -> std::io::Result<()> {
        let at = folder("broken", true)?;
        std::fs::write(at.join(".claude/settings.local.json"), "{ not json")?;
        let (files, dir) = (SettingsFiles { home: None }, at.display().to_string());
        let shown = files.always_allowed(&dir, &[]);
        assert!(shown[0].problem.is_some());
        assert!(files.take_back(&dir, &rule("Bash(ls:*)")).is_err());
        std::fs::remove_dir_all(at)
    }

    #[test]
    fn every_ai_asks_before_it_acts() {
        let asks_first = |id: &str| id.parse().map(engine::ProviderId::asks_host_approvals);
        for id in ["claude", "deepseek", "codex", "antigravity", "grok", "oathbreaker", "nanogpt"] {
            assert_eq!(asks_first(id), Ok(true), "{id}: Settings says so under Always allowed");
        }
    }
}
