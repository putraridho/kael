//! What the `/skill` screen asks of the session: the skill files on disk, and skills.sh and
//! GitHub over the network.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, PoisonError};

use kael_approval::application::extension_library::{self as library, Entry, Kind, Library, Origin, SkillTarget};
use kael_approval::application::extensions::Places;
use kael_backend::infrastructure::plugin_list;
use kael_backend::infrastructure::skills_registry::{self as registry, Skill, SkillFile};

use crate::views::skill_screen::{Answer, SkillHost, SkillItem};

/// The skill being written when the screen was closed: its name and text, for as long as Kael runs.
static DRAFT: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

pub(super) struct Skills {
    pub places: Places,
    pub home: Option<String>,
    pub local_only: bool,
    pub client: registry::Client,
    pub runtime: tokio::runtime::Handle,
}

impl Skills {
    fn library(&self) -> Library {
        plugin_list::library(&self.places.project, self.home.as_deref().map(Path::new), &crate::render::taken_names())
    }

    /// What `lib` has for the screen: the person's own, then those of each plugin, and at the end of each
    /// the ones that can't run.
    fn shelf_of(&self, lib: &Library) -> Vec<SkillItem> {
        let mut skills: Vec<SkillItem> = lib.skills().map(|e| self.item(e, false)).collect();
        skills.extend(lib.disabled.iter().map(|e| self.item(e, true)));
        skills.extend(lib.broken.iter().map(|(e, why)| SkillItem { broken: Some(why.clone()), description: why.clone(), ..self.item(e, false) }));
        skills.sort_by(|a, b| (&a.plugin, a.broken.is_some(), &a.name).cmp(&(&b.plugin, b.broken.is_some(), &b.name)));
        skills
    }

    /// `path` as the person would write it: from the project, or from their home folder.
    fn shown(&self, path: &Path) -> String {
        if let Ok(rel) = path.strip_prefix(&self.places.project) {
            return rel.display().to_string();
        }
        match self.home.as_ref().and_then(|home| path.strip_prefix(home).ok()) {
            Some(rel) => format!("~/{}", rel.display()),
            None => path.display().to_string(),
        }
    }

    fn item(&self, e: &Entry, off: bool) -> SkillItem {
        let body = e.steps.first().map(|s| s.body.clone()).unwrap_or_default();
        let first = || body.lines().map(|l| l.trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or_default().to_string();
        SkillItem {
            name: e.name.clone(),
            description: if e.meta.description.is_empty() { first() } else { e.meta.description.clone() },
            hint: e.meta.hint.clone(),
            from: match &e.origin {
                Origin::Project => "this project".into(),
                Origin::User => "all projects".into(),
                Origin::Extension(name) | Origin::Plugin(name) => format!("from {name}"),
            },
            mode: e.meta.mode.map(|m| m.to_string()),
            shown_file: self.shown(&e.path),
            file: e.path.clone(),
            body,
            off,
            from_extension: matches!(e.origin, Origin::Extension(_) | Origin::Plugin(_)),
            plugin: match &e.origin {
                Origin::Plugin(name) => Some(name.clone()),
                _ => None,
            },
            broken: None,
        }
    }

    /// The folder for a new skill of `target`. A project's own must not lead out of the project.
    fn folder(&self, target: SkillTarget) -> Result<PathBuf, String> {
        let dir = library::skills_dir(&self.places, target).ok_or("there is no config folder to keep it in")?;
        let real = dir.ancestors().find_map(|d| d.canonicalize().ok());
        let inside = self.places.project.canonicalize().is_ok_and(|project| real.as_ref().is_some_and(|d| d.starts_with(project)));
        if target == SkillTarget::Project && !inside {
            return Err(format!("{} leads to a folder outside this project", self.shown(&dir)));
        }
        Ok(dir)
    }

    /// A skill just made is on, also when one of its name was off before it was deleted.
    fn made(&self, name: &str) -> Result<(), String> {
        library::set_skill_enabled(&self.places, name, true)
    }

    /// Answer `asking` on a channel, without holding up the screen.
    fn answer<T: Send + 'static>(&self, asking: impl std::future::Future<Output = Result<T, String>> + Send + 'static) -> Answer<T> {
        let (tx, rx) = mpsc::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(asking.await);
        });
        rx
    }
}

impl SkillHost for Skills {
    fn shelf(&self) -> Vec<SkillItem> {
        self.shelf_of(&self.library())
    }

    fn closed(&self) -> Option<String> {
        self.local_only.then(|| "Local-only privacy is on, so Kael doesn't contact skills.sh. You can turn it off with /privacy.".into())
    }

    fn search(&self, text: &str) -> Option<Answer<Vec<Skill>>> {
        let (client, text) = (self.client.clone(), text.to_string());
        if text.is_empty() {
            return registry::browsing_enabled().then(|| self.answer(async move { registry::fetch_popular(&client).await }));
        }
        Some(self.answer(async move { registry::fetch_search(&client, &text).await }))
    }

    fn read(&self, skill: &Skill) -> Answer<Vec<SkillFile>> {
        let (client, skill) = (self.client.clone(), skill.clone());
        self.answer(async move { registry::fetch_skill_files(&client, &skill).await })
    }

    fn taken(&self, name: &str) -> Option<String> {
        if name.len() > library::LONGEST_NAME {
            return Some(format!("a name can have at most {} letters", library::LONGEST_NAME));
        }
        if !library::valid_name(name) || library::SKILL_WORDS.contains(&name) {
            return Some(format!("a skill can't be called {}", crate::render::clean(name)));
        }
        if crate::render::taken_names().contains(&format!("/{name}").as_str()) {
            return Some(format!("/{name} is already one of Kael's commands"));
        }
        let lib = self.library();
        lib.entries.iter().chain(&lib.disabled).chain(lib.broken.iter().map(|(e, _)| e)).find(|e| e.name == name).map(|e| format!("you already have a {} called {name}", e.kind.noun()))
    }

    fn has_own_folder(&self) -> bool {
        self.places.user.is_some()
    }

    fn add(&self, target: SkillTarget, name: &str, files: &[SkillFile]) -> Result<(), String> {
        let dir = self.folder(target)?;
        let files: Vec<(String, String)> = files.iter().map(|f| (f.path.clone(), f.contents.clone())).collect();
        library::install_skill_files_in(&dir, name, &files)?;
        self.made(name)
    }

    fn write(&self, target: SkillTarget, name: &str, text: &str) -> Result<(), String> {
        self.folder(target)?;
        library::write_skill(&self.places, target, name, text)?;
        self.made(name)
    }

    fn turn(&self, name: &str, on: bool) -> Result<(), String> {
        library::set_skill_enabled(&self.places, name, on)
    }

    /// Through a link further up, the folder that goes is somewhere else than it looks: the real
    /// one is named then.
    fn deletes(&self, file: &Path) -> String {
        let folder = file.parent().unwrap_or(file);
        if folder.is_symlink() {
            return format!("This deletes the link {}. The folder it leads to stays.", self.shown(folder));
        }
        let real = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
        let plain = |base: &Path| folder.strip_prefix(base).ok().zip(base.canonicalize().ok()).is_some_and(|(rel, base)| base.join(rel) == real);
        let as_it_looks = plain(&self.places.project) || self.home.as_ref().is_some_and(|home| plain(Path::new(home)));
        let named = if as_it_looks { self.shown(folder) } else { real.display().to_string() };
        format!("This deletes the folder {named} and everything in it. Kael can't bring it back.")
    }

    fn delete(&self, file: &Path) -> Result<(), String> {
        let lib = self.library();
        let entry = lib.of_kind(Kind::Skill).chain(&lib.disabled).chain(lib.broken.iter().map(|(e, _)| e)).find(|e| e.path == file);
        library::remove_skill(&self.places, entry.ok_or("it is not there any more")?).map(drop)
    }

    fn editor(&self) -> String {
        use kael_shared::infrastructure::env_file::lookup;
        crate::app::host::editor::editor_command(lookup("VISUAL").as_deref(), lookup("EDITOR").as_deref()).0
    }

    fn draft(&self) -> (String, String) {
        DRAFT.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn keep_draft(&self, name: &str, text: &str) {
        *DRAFT.lock().unwrap_or_else(PoisonError::into_inner) = (name.to_string(), text.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_approval::application::extension_library::Step;

    #[tokio::test]
    async fn the_shelf_has_the_persons_own_then_those_of_each_plugin_with_the_broken_ones_last() {
        let host = Skills { places: Places { project: "/p".into(), user: None }, home: None, local_only: true, client: registry::client(), runtime: tokio::runtime::Handle::current() };
        let entry = |name: &str, kind, origin| Entry { name: name.into(), kind, origin, meta: Default::default(), steps: vec![Step { title: name.into(), body: "x".into() }], path: "/p/x".into(), fills: None };
        let lib = Library {
            entries: vec![entry("kit:go", Kind::Command, Origin::Plugin("kit".into())), entry("a:do", Kind::Command, Origin::Plugin("a".into())), entry("tidy", Kind::Skill, Origin::User), entry("mine", Kind::Command, Origin::User)],
            disabled: vec![entry("off", Kind::Skill, Origin::User)],
            broken: vec![(entry("kit:bad", Kind::Command, Origin::Plugin("kit".into())), "no body".into()), (entry("a:bad", Kind::Command, Origin::Plugin("a".into())), "no body".into()), (entry("empty", Kind::Skill, Origin::User), "no body".into())],
            ..Library::default()
        };
        let shelf = host.shelf_of(&lib);
        assert_eq!(shelf.iter().map(|skill| (skill.name.as_str(), skill.broken.is_some())).collect::<Vec<_>>(), [("off", false), ("tidy", false), ("empty", true), ("a:do", false), ("a:bad", true), ("kit:go", false), ("kit:bad", true)]);
        assert!(shelf.iter().all(|skill| skill.from_extension == skill.plugin.is_some()), "one of a plugin can't be deleted here");
    }
}
