//! What the `/skill` screen asks of the session: the skill files on disk, and skills.sh and
//! GitHub over the network.

use std::path::Path;
use std::sync::mpsc;

use kael_approval::application::extension_library::{self as library, Entry, Kind, Library, Origin, SkillTarget};
use kael_approval::application::extensions::Places;
use kael_backend::infrastructure::skills_registry::{self as registry, Skill, SkillFile};

use crate::views::skill_screen::{Answer, Shelf, SkillHost, SkillItem};

pub(super) struct Skills {
    pub places: Places,
    pub home: Option<String>,
    pub local_only: bool,
    pub client: registry::Client,
    pub runtime: tokio::runtime::Handle,
}

impl Skills {
    fn library(&self) -> Library {
        Library::discover(&self.places, &crate::render::command_names())
    }

    fn entry(&self, name: &str) -> Result<Entry, String> {
        let lib = self.library();
        let found = lib.of_kind(Kind::Skill).chain(&lib.disabled).find(|e| e.name == name).cloned();
        found.ok_or_else(|| format!("there is no skill called {name} any more"))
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
                Origin::Extension(name) => format!("from {name}"),
            },
            mode: e.meta.mode.map(|m| m.to_string()),
            shown_file: self.shown(&e.path),
            file: e.path.clone(),
            body,
            off,
            from_extension: matches!(e.origin, Origin::Extension(_)),
        }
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
    fn shelf(&self) -> Shelf {
        let lib = self.library();
        let mut skills: Vec<SkillItem> = lib.of_kind(Kind::Skill).map(|e| self.item(e, false)).collect();
        skills.extend(lib.disabled.iter().map(|e| self.item(e, true)));
        let problems = lib.problems.iter().filter(|p| p.contains("SKILL.md")).map(|p| p.replacen(&format!("{}/", self.places.project.display()), "", 1)).collect();
        Shelf { skills, problems }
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
        if !library::valid_name(name) || library::SKILL_WORDS.contains(&name) {
            return Some(format!("a skill can't be called {}", crate::render::clean(name)));
        }
        if crate::render::command_names().contains(&format!("/{name}").as_str()) {
            return Some(format!("/{name} is already one of Kael's commands"));
        }
        let lib = self.library();
        lib.entries.iter().chain(&lib.disabled).find(|e| e.name == name).map(|e| format!("you already have a {} called {name}", e.kind.noun()))
    }

    fn has_own_folder(&self) -> bool {
        self.places.user.is_some()
    }

    fn add(&self, target: SkillTarget, name: &str, files: &[SkillFile]) -> Result<(), String> {
        let dir = library::skills_dir(&self.places, target).ok_or("there is no config folder to keep it in")?;
        let files: Vec<(String, String)> = files.iter().map(|f| (f.path.clone(), f.contents.clone())).collect();
        library::install_skill_files_in(&dir, name, &files).map(drop)
    }

    fn write(&self, target: SkillTarget, name: &str, text: &str) -> Result<(), String> {
        library::write_skill(&self.places, target, name, text).map(drop)
    }

    fn turn(&self, name: &str, on: bool) -> Result<(), String> {
        library::set_skill_enabled(&self.places, name, on)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        library::remove_skill(&self.places, &self.entry(name)?).map(drop)
    }
}
