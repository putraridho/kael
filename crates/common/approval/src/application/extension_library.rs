//! Custom slash commands, skills and recipes written as markdown files.
//!
//! * a command is `<dir>/commands/<name>.md`: the body is the prompt, `$ARGUMENTS` (or `$1`..`$9`)
//!   is what was typed after `/<name>`;
//! * a skill is `<dir>/skills/<name>/SKILL.md`, used the same way: a described piece of know-how
//!   the person calls by name;
//! * a recipe is `<dir>/recipes/<name>.md`: every `## heading` starts a step, and the steps run
//!   one after the other, each as its own turn, stopping at the first that does not answer.
//!
//! `<dir>` is searched in this order, the first definition of a name wins: the project's `.jev`
//! (`.claude/commands` and `.claude/skills` are read too, for what people already wrote), the user's config
//! folder, then the installed extensions. A name may not shadow a built-in command.

use std::path::{Path, PathBuf};

use kael_shared::application::kael_paths;
use kael_shared::domain::kael_names;

use crate::domain::extension_frontmatter as frontmatter;
use crate::domain::extension_frontmatter::Meta;
use crate::application::extensions::Places;
use crate::domain::mode::Mode;
use crate::domain::plugin_text::{self, Folders};
use crate::domain::visible_text::visible;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Skill,
    Recipe,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Command, Kind::Skill, Kind::Recipe];

    pub fn dir(self) -> &'static str {
        match self {
            Kind::Command => "commands",
            Kind::Skill => "skills",
            Kind::Recipe => "recipes",
        }
    }

    pub fn noun(self) -> &'static str {
        match self {
            Kind::Command => "command",
            Kind::Skill => "skill",
            Kind::Recipe => "recipe",
        }
    }
}

/// Where an entry came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Project,
    User,
    Extension(String),
    /// A plugin of Claude Code's, Codex's, Antigravity's or Grok's.
    Plugin(String),
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::Project => f.write_str("project"),
            Origin::User => f.write_str("user"),
            Origin::Extension(name) => write!(f, "extension {name}"),
            Origin::Plugin(name) => write!(f, "plugin {name}"),
        }
    }
}

/// One step of an entry: a command or skill has exactly one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub origin: Origin,
    pub meta: Meta,
    pub steps: Vec<Step>,
    /// The file it was read from.
    pub path: PathBuf,
    /// For one of a plugin: how its text is filled in.
    pub fills: Option<Fills>,
}

/// What a plugin's text is filled in with besides what was typed: see [`plugin_text`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fills {
    /// What the text calls the arguments, in their order.
    pub names: Vec<String>,
    pub folders: Folders,
    /// There are more files next to the skill's own, which the AI is told of.
    pub has_files: bool,
    /// Another name that runs it: the one in its header, where its folder has another.
    pub also: Option<String>,
}

/// What the plugins bring. The names are whole ones, `<plugin>:<name>`.
#[derive(Debug, Clone, Default)]
pub struct OfPlugins {
    pub entries: Vec<Entry>,
    /// Those that can't be run as their file is, and why.
    pub problems: Vec<(String, String)>,
    /// The same ones as entries without their text.
    pub broken: Vec<(Entry, String)>,
    /// Those that nothing is wrong with and that don't run now, and why.
    pub asleep: Vec<(String, String)>,
}

/// What running an entry asks of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// How the turns are named in the session log, e.g. `/review-pr 12`.
    pub label: String,
    pub mode: Option<Mode>,
    /// The prompts to run in order, each with the title to show for it.
    pub prompts: Vec<(String, String)>,
    /// What the person typed after the name of a plugin's text: only that is theirs, so only that
    /// can ask for workers or for none. `None` where the text is their own.
    pub typed: Option<String>,
}

/// Fill `$ARGUMENTS` and `$1`..`$9` in `body`. Arguments given to a body that never mentions
/// them are appended, so they are not lost.
pub fn expand(body: &str, args: &str) -> String {
    let args = args.trim();
    let words: Vec<&str> = args.split_whitespace().collect();
    let mentions = body.contains("$ARGUMENTS") || (1..=9).any(|n| body.contains(&format!("${n}")));
    let mut out = String::with_capacity(body.len() + args.len());
    let mut rest = body;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("$ARGUMENTS") {
            out.push_str(args);
            rest = after;
        } else if let Some(n) = tail[1..].chars().next().and_then(|c| c.to_digit(10)).filter(|n| *n >= 1) {
            out.push_str(words.get(n as usize - 1).copied().unwrap_or(""));
            rest = &tail[2..];
        } else {
            out.push('$');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    if !mentions && !args.is_empty() {
        out.push_str(&format!("\n\nArguments: {args}"));
    }
    out
}

impl Entry {
    /// What runs when it is called with `args`. A plugin's text that starts with `/` gets a line
    /// break before it: the command line of Claude Code takes `/name` for a command of its own
    /// there, and runs that one's shell lines without the AI. The folder of its files comes last,
    /// because a chat goes by its first words.
    /// FOUND with claude 2.1.358 (2026-12-25).
    pub fn invoke(&self, args: &str) -> Invocation {
        let label = if args.trim().is_empty() { format!("/{}", self.name) } else { format!("/{} {}", self.name, args.trim()) };
        let text = |body: &str| match &self.fills {
            None => expand(body, args),
            Some(Fills { names, folders, has_files, .. }) => {
                let mut text = plugin_text::filled_in(body, args, names, folders);
                if text.starts_with('/') {
                    text.insert(0, '\n');
                }
                if *has_files {
                    text.push_str(&format!("\n\nThe files that this skill names are in {}.", folders.skill));
                }
                text
            }
        };
        let prompts = self.steps.iter().map(|s| (s.title.clone(), text(&s.body))).collect();
        Invocation { label, mode: self.meta.mode, prompts, typed: self.fills.as_ref().map(|_| args.trim().to_string()) }
    }

    /// Whether `/skill` has it: a skill, or anything that a plugin brings.
    pub fn is_in_skills(&self) -> bool {
        self.kind == Kind::Skill || matches!(self.origin, Origin::Plugin(_))
    }

    /// `/name [hint]`, the way a listing shows it.
    pub fn usage(&self) -> String {
        if self.meta.hint.is_empty() {
            format!("/{}", self.name)
        } else {
            format!("/{} {}", self.name, self.meta.hint)
        }
    }
}

/// Split a recipe body into steps at `## ` headings; text before the first heading is context
/// that goes at the head of the first step. No headings: one step.
fn recipe_steps(body: &str, name: &str) -> Vec<Step> {
    let mut preamble = String::new();
    let mut steps: Vec<Step> = Vec::new();
    for line in body.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            steps.push(Step { title: title.trim().to_string(), body: String::new() });
        } else if let Some(step) = steps.last_mut() {
            step.body.push_str(line);
            step.body.push('\n');
        } else {
            preamble.push_str(line);
            preamble.push('\n');
        }
    }
    if steps.is_empty() {
        return vec![Step { title: name.to_string(), body: body.trim().to_string() }];
    }
    for step in &mut steps {
        step.body = step.body.trim().to_string();
    }
    let preamble = preamble.trim();
    if !preamble.is_empty() {
        steps[0].body = format!("{preamble}\n\n{}", steps[0].body);
    }
    steps
}

/// Words `/skill` reads itself, so a skill cannot be created under them.
pub const SKILL_WORDS: [&str; 4] = ["list", "show", "new", "add"];

/// Where `/skill new <name>` puts the file.
pub fn skill_path(places: &Places, name: &str) -> PathBuf {
    kael_paths::project_folder(&places.project).join("skills").join(name).join("SKILL.md")
}

/// Start a skill in the project: a `SKILL.md` with a header and a body to fill in. Never
/// overwrites a file that is there. Returns the path written.
pub fn create_skill(places: &Places, name: &str, description: &str) -> Result<PathBuf, String> {
    let path = skill_path(places, name);
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    let description = description.trim().replace('\n', " ");
    let description = if description.is_empty() { "What this skill is for, in one line".to_string() } else { description };
    let text = format!(
        "---\ndescription: {description}\nhint: [what to apply it to]\n---\nWrite what the agent should do when this skill is called.\n\n$ARGUMENTS is what was typed after the skill's name.\n"
    );
    std::fs::create_dir_all(path.parent().expect("a skill path has a folder")).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Save a skill whose text the person wrote, described by its first line. Never overwrites one.
pub fn write_skill(places: &Places, target: SkillTarget, name: &str, text: &str) -> Result<PathBuf, String> {
    let dir = skills_dir(places, target).ok_or("there is no config folder to keep it in")?;
    let text = text.trim();
    let first: String = text.lines().next().unwrap_or_default().chars().take(DESCRIBED_BY).collect();
    install_skill_files_in(&dir, name, &[("SKILL.md".to_string(), format!("---\ndescription: {}\n---\n{text}\n", first.trim()))])
}

/// How much of a skill's first line describes it.
const DESCRIBED_BY: usize = 100;

/// The most letters a name may have.
pub const LONGEST_NAME: usize = 40;

/// A name that can be typed after a slash: lowercase letters, digits, `-` and `_`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= LONGEST_NAME && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// [`valid_name`], or that of a plugin's skill or command: `<plugin>:<name>`.
pub fn can_be_called(name: &str) -> bool {
    valid_name(name) || is_of_a_plugin(name) && name.len() <= 200 && visible(name) == name && !name.contains(|c: char| c.is_whitespace() || c == '/')
}

/// Whether `name` is one that only a plugin's skill or command can have.
pub fn is_of_a_plugin(name: &str) -> bool {
    name.split_once(':').is_some_and(|(plugin, rest)| !plugin.is_empty() && !rest.is_empty())
}

/// `rel` joined onto `skill_dir`, staying inside it: rejects absolute paths, `..` and the
/// other spellings that would write outside the skill's folder, on Windows too (a drive, and a
/// name it would shorten to another). `None` is an unsafe path.
fn safe_skill_path(skill_dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') {
        return None;
    }
    let mut out = skill_dir.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', '\0', ':']) || part.ends_with(['.', ' ']) {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Where a new skill goes: this project, or the person's own (every project).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillTarget {
    /// `<project>/.kael/skills/` (or `.jev/skills/` in a project that only has the older folder).
    Project,
    /// `<config>/skills/` (`~/.config/kael/skills/`).
    User,
}

/// The folder new skills of `target` are written to; `None` for `User` without a home.
pub fn skills_dir(places: &Places, target: SkillTarget) -> Option<PathBuf> {
    match target {
        SkillTarget::Project => Some(kael_paths::project_folder(&places.project).join(Kind::Skill.dir())),
        SkillTarget::User => places.user.as_ref().map(|u| u.join(Kind::Skill.dir())),
    }
}

/// Install a skill's files from the skills.sh registry into the project's `.kael/skills/<slug>/`
/// folder, where [`Library::discover`] finds them next time. `files` are `(path, contents)`
/// from the registry's detail endpoint; every path must stay inside the skill's folder.
/// Never overwrites a file that is there. Returns the skill folder.
pub fn install_skill_files(project: &Path, slug: &str, files: &[(String, String)]) -> Result<PathBuf, String> {
    install_skill_files_in(&kael_paths::project_folder(project).join(Kind::Skill.dir()), slug, files)
}

/// [`install_skill_files`] into any skills folder (see [`skills_dir`]). Two names that this disk
/// holds for one (`SKILL.md`, `skill.md`) are refused, so what was read is what is kept. On failure nothing
/// stays behind.
pub fn install_skill_files_in(skills_dir: &Path, slug: &str, files: &[(String, String)]) -> Result<PathBuf, String> {
    if !valid_name(slug) {
        return Err(format!("`{slug}` is not a usable skill name (lowercase letters, digits, - and _)"));
    }
    if files.is_empty() {
        return Err("the skill has no files to install".to_string());
    }
    let dir = skills_dir.join(slug);
    if dir.exists() {
        return Err(format!("{} is already a skill there", slug));
    }
    let mut paths = Vec::with_capacity(files.len());
    for (rel, _) in files {
        let Some(path) = safe_skill_path(&dir, rel) else {
            return Err(format!("{slug}: `{rel}` is not a safe file path"));
        };
        paths.push(path);
    }
    if !files.iter().any(|(rel, _)| rel == "SKILL.md") {
        return Err(format!("{slug}: there is no SKILL.md"));
    }
    for (path, (_, contents)) in paths.iter().zip(files) {
        let parent = path.parent().expect("a skill file has a parent folder");
        let new = || std::fs::OpenOptions::new().write(true).create_new(true).open(path);
        let written = std::fs::create_dir_all(parent).and_then(|()| std::io::Write::write_all(&mut new()?, contents.as_bytes()));
        if let Err(e) = written {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("{}: {e}", path.display()));
        }
    }
    Ok(dir)
}

/// Delete a skill the person added (a project or user skill): its whole folder. A skill an
/// extension brought cannot be removed, only turned off. Returns the folder removed.
pub fn remove_skill(places: &Places, entry: &Entry) -> Result<PathBuf, String> {
    if entry.kind != Kind::Skill {
        return Err(format!("/{} is a {}, not a skill", entry.name, entry.kind.noun()));
    }
    if let Origin::Extension(ext) = &entry.origin {
        return Err(format!("/{} comes with the extension {ext}: turn it off instead", entry.name));
    }
    if let Origin::Plugin(plugin) = &entry.origin {
        return Err(format!("/{} comes with the plugin {plugin}: turn it off instead", entry.name));
    }
    let folder = entry.path.parent().ok_or_else(|| format!("{} has no folder", entry.path.display()))?;
    let inside_a_root = roots(places, Kind::Skill).iter().any(|root| root.origin == entry.origin && folder.parent() == Some(root.dir.as_path()));
    if !inside_a_root {
        return Err(format!("{} is not in a skills folder", folder.display()));
    }
    std::fs::remove_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(folder.to_path_buf())
}

/// The file that lists the skills the person turned off, one name a line.
const DISABLED_FILE: &str = "skills-disabled";

/// The names of the skills turned off ([`set_skill_enabled`]); none without a config folder.
pub fn disabled_skills(places: &Places) -> std::collections::BTreeSet<String> {
    places.user.as_ref().and_then(|user| read_disabled(&user.join(DISABLED_FILE)).ok()).unwrap_or_default()
}

/// The names in the file at `path`; none when it isn't there.
fn read_disabled(path: &Path) -> std::io::Result<std::collections::BTreeSet<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().map(str::trim).filter(|l| can_be_called(l)).map(String::from).collect()),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(why) => Err(why),
    }
}

/// Turn a skill on or off for every project: an off skill is left out of
/// [`Library::entries`] (it is in [`Library::disabled`]), so no session can call it. A list that
/// can't be read is left as it is: written anew, every other skill in it would be on again. The new
/// list takes the old one's place whole, also where that is a link to a file kept elsewhere.
pub fn set_skill_enabled(places: &Places, name: &str, on: bool) -> Result<(), String> {
    if !can_be_called(name) {
        return Err(format!("`{name}` is not a skill name"));
    }
    let user = places.user.as_ref().ok_or("there is no config folder to remember it in")?;
    let path = user.join(DISABLED_FILE);
    let mut off = read_disabled(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let changed = if on { off.remove(name) } else { off.insert(name.to_string()) };
    if !changed {
        return Ok(());
    }
    let text: String = off.iter().map(|n| format!("{n}\n")).collect();
    let target = path.canonicalize().unwrap_or_else(|_| path.clone());
    let next = target.with_extension(format!("{}.new", std::process::id()));
    std::fs::create_dir_all(user)
        .and_then(|()| std::fs::write(&next, text))
        .and_then(|()| std::fs::rename(&next, &target))
        .map_err(|e| {
            let _ = std::fs::remove_file(&next);
            format!("{}: {e}", path.display())
        })
}

#[derive(Debug, Clone, Default)]
pub struct Library {
    pub entries: Vec<Entry>,
    /// Skills the person turned off ([`set_skill_enabled`]): found, but never run.
    pub disabled: Vec<Entry>,
    /// Skill files that cannot be run, without their text, and why: for mending or deleting them.
    pub broken: Vec<(Entry, String)>,
    /// Files that were skipped and why, one line each.
    pub problems: Vec<String>,
    /// Why something of a plugin doesn't run, by its name.
    pub of_plugins: Vec<(String, String)>,
}

struct Root {
    dir: PathBuf,
    origin: Origin,
}

/// Where definitions are looked for, first one holding a name wins: the person's own, then
/// the extensions they installed, then the project's. A repository cannot take over a name
/// the person already uses (`/deploy` doing something else than they expect).
fn roots(places: &Places, kind: Kind) -> Vec<Root> {
    let mut roots = Vec::new();
    if let Some(user) = &places.user {
        roots.push(Root { dir: user.join(kind.dir()), origin: Origin::User });
        for ext in crate::application::extension_market::installed_dirs(user) {
            let name = ext.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            roots.push(Root { dir: ext.join(kind.dir()), origin: Origin::Extension(name) });
        }
    }
    for dir in kael_names::project_dirs(&places.project, kind.dir()) {
        roots.push(Root { dir, origin: Origin::Project });
    }
    if matches!(kind, Kind::Command | Kind::Skill) {
        roots.push(Root { dir: places.project.join(".claude").join(kind.dir()), origin: Origin::Project });
    }
    roots
}

/// What a definition file says, or why it cannot be run.
fn read_steps(kind: Kind, name: &str, path: &Path) -> Result<(Meta, Vec<Step>), String> {
    let doc = frontmatter::parse(&kael_shared::application::file_of_anybody::read_to_string(path).map_err(|e| e.to_string())?)?;
    if doc.body.is_empty() {
        return Err("nothing to run, the file has no body".into());
    }
    let steps = match kind {
        Kind::Recipe => recipe_steps(&doc.body, name),
        Kind::Command | Kind::Skill => vec![Step { title: name.to_string(), body: doc.body }],
    };
    Ok((doc.meta, steps))
}

/// The files of one root: `(name, path)`. Skills are folders holding `SKILL.md`. One without that which is
/// a plugin of Claude Code's is none: `/plugins` has it.
fn candidates(root: &Root, kind: Kind) -> Vec<(String, PathBuf)> {
    let Ok(read) = std::fs::read_dir(&root.dir) else { return Vec::new() };
    let mut found: Vec<(String, PathBuf)> = read
        .filter_map(Result::ok)
        .filter_map(|e| {
            let path = e.path();
            match kind {
                Kind::Skill if path.is_dir() && (path.join("SKILL.md").exists() || !path.join(".claude-plugin/plugin.json").exists()) => {
                    let name = path.file_name()?.to_string_lossy().into_owned();
                    Some((name, path.join("SKILL.md")))
                }
                Kind::Command | Kind::Recipe if path.extension().is_some_and(|x| x == "md") => {
                    Some((path.file_stem()?.to_string_lossy().into_owned(), path))
                }
                _ => None,
            }
        })
        .collect();
    found.sort();
    found
}

impl Library {
    /// Everything found under the roots; `builtin` are the slash command names a file may not take.
    pub fn discover(places: &Places, builtin: &[&str]) -> Self {
        let mut lib = Self::found(places, builtin);
        let off = disabled_skills(places);
        let (disabled, entries) = std::mem::take(&mut lib.entries).into_iter().partition(|e| e.kind == Kind::Skill && off.contains(&e.name));
        lib.entries = entries;
        lib.disabled = disabled;
        lib
    }

    /// [`Library::discover`] with the skills that are turned off in their place among the entries,
    /// for a list that shows both.
    pub fn found(places: &Places, builtin: &[&str]) -> Self {
        let mut lib = Library::default();
        for kind in Kind::ALL {
            for root in roots(places, kind) {
                for (name, path) in candidates(&root, kind) {
                    lib.load(kind, &root.origin, &name, &path, builtin);
                }
            }
        }
        lib
    }

    fn set_off_aside(&mut self, off: &std::collections::BTreeSet<String>) {
        let (disabled, entries): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries).into_iter().partition(|e| e.is_in_skills() && off.contains(&e.name));
        self.entries = entries;
        self.disabled.extend(disabled);
    }

    /// With what the plugins bring: the first of a name counts, and none can have a name of the
    /// person's own.
    pub fn with_plugins(mut self, places: &Places, found: OfPlugins) -> Self {
        for entry in found.entries.into_iter().filter(|entry| is_of_a_plugin(&entry.name) && can_be_called(&entry.name)) {
            if self.entries.iter().all(|known| known.name != entry.name) {
                self.entries.push(entry);
            }
        }
        self.set_off_aside(&disabled_skills(places));
        self.broken.extend(found.broken);
        self.problems.extend(found.problems.iter().map(|(_, why)| why.clone()));
        let names = |entry: &Entry| entry.fills.as_ref().and_then(|fills| fills.also.clone()).into_iter().chain([entry.name.clone()]);
        let off = self.disabled.iter().filter(|entry| is_of_a_plugin(&entry.name)).flat_map(names).map(|name| (name.clone(), format!("you turned /{name} off in /skill")));
        self.of_plugins = [found.problems, found.asleep, off.collect()].concat();
        self
    }

    /// What `/skill` has.
    pub fn skills(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| entry.is_in_skills())
    }

    fn load(&mut self, kind: Kind, origin: &Origin, name: &str, path: &Path, builtin: &[&str]) {
        let shown = path.display();
        let why = if !valid_name(name) {
            format!("`{name}` is not a usable name (at most {LONGEST_NAME} lowercase letters, digits, - and _)")
        } else if builtin.contains(&format!("/{name}").as_str()) {
            format!("/{name} is a built-in command and cannot be replaced")
        } else if let Some(held) = self.entries.iter().find(|e| e.name == name) {
            if *origin == Origin::Project && held.origin != Origin::Project {
                self.problems.push(format!("{shown}: /{name} is already defined in your own files, which win"));
            }
            return;
        } else {
            match read_steps(kind, name, path) {
                Ok((meta, steps)) => return self.entries.push(Entry { name: name.to_string(), kind, origin: origin.clone(), meta, steps, path: path.to_path_buf(), fills: None }),
                Err(why) => why,
            }
        };
        self.problems.push(format!("{shown}: {why}"));
        if kind == Kind::Skill && path.is_file() {
            self.broken.push((Entry { name: name.to_string(), kind, origin: origin.clone(), meta: Meta::default(), steps: Vec::new(), path: path.to_path_buf(), fills: None }, why));
        }
    }

    /// The one called `name`; capitals count only where two of a plugin differ in them. The name of
    /// one that is turned off runs no other that also has it.
    pub fn find(&self, name: &str) -> Option<&Entry> {
        let also = |entry: &Entry| entry.fills.as_ref().and_then(|fills| fills.also.clone());
        let is_almost = |known: &str| is_of_a_plugin(known) && known.eq_ignore_ascii_case(name);
        let by = |is_it: &dyn Fn(&Entry) -> bool| self.entries.iter().find(|entry| is_it(entry));
        if self.disabled.iter().any(|entry| is_of_a_plugin(name) && entry.name == name) {
            return None;
        }
        by(&|entry| entry.name == name)
            .or_else(|| by(&|entry| also(entry).as_deref() == Some(name)))
            .or_else(|| by(&|entry| is_almost(&entry.name)))
            .or_else(|| by(&|entry| also(entry).as_deref().is_some_and(is_almost)))
    }

    /// What to say of the `/name` that nothing has, where a plugin brings something with that name.
    pub fn is_a_plugins(&self, name: &str) -> Option<String> {
        let of_a_plugin = self.entries.iter().find(|entry| entry.name.split_once(':').is_some_and(|(_, last)| last == name))?;
        Some(format!("unknown command /{name}. Did you mean /{}?", of_a_plugin.name))
    }

    /// Why nothing can be run by `name`, though there is a file for it. Its name can be one that
    /// nobody can type: with capitals, or with spaces, for which `-` stands here.
    pub fn problem_of(&self, name: &str) -> Option<&str> {
        if is_of_a_plugin(name) {
            return self.of_plugins.iter().find(|(of, _)| of.eq_ignore_ascii_case(name)).map(|(_, why)| why.as_str());
        }
        let is_called = |file: &std::ffi::OsStr| file.to_string_lossy().replace(' ', "-").eq_ignore_ascii_case(name);
        let is_its_file = |file: &Path| match file.file_name()?.to_str()? {
            "SKILL.md" => Some(is_called(file.parent()?.file_name()?)),
            _ => Some(is_called(file.file_stem()?)),
        };
        let of_its_file = |problem: &&String| problem.split_once(": ").and_then(|(file, _)| is_its_file(Path::new(file))) == Some(true);
        self.problems.iter().find(of_its_file).map(String::as_str)
    }

    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.kind == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn skills_are_installed_turned_off_and_removed_in_their_own_folder() {
        let root = temp("skill-admin");
        let places = Places { project: root.join("proj"), user: Some(root.join("cfg")) };
        let files = vec![("SKILL.md".to_string(), "---\ndescription: Review\n---\nReview it.".to_string()), ("ref/notes.md".to_string(), "n".to_string())];
        let user_dir = skills_dir(&places, SkillTarget::User).unwrap();
        let dir = install_skill_files_in(&user_dir, "review", &files).unwrap();
        assert!(dir.join("ref/notes.md").is_file());
        assert!(install_skill_files_in(&user_dir, "review", &files).unwrap_err().contains("already"));
        assert!(install_skill_files_in(&user_dir, "x", &[("../evil".into(), "e".into()), ("SKILL.md".into(), "b".into())]).is_err());
        assert!(!user_dir.join("x").exists(), "a refused install writes nothing");
        assert!(install_skill_files_in(&user_dir, "y", &[("a.md".into(), "b".into())]).unwrap_err().contains("SKILL.md"));

        set_skill_enabled(&places, "review", false).unwrap();
        let lib = Library::discover(&places, BUILTIN);
        assert!(lib.find("review").is_none(), "an off skill cannot run");
        assert_eq!(lib.disabled.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["review"]);
        set_skill_enabled(&places, "review", true).unwrap();
        let lib = Library::discover(&places, BUILTIN);
        let entry = lib.find("review").unwrap().clone();
        assert!(lib.disabled.is_empty());
        let list = root.join("cfg").join(DISABLED_FILE);
        std::fs::write(&list, b"review\nothers\n\xff").unwrap();
        assert!(set_skill_enabled(&places, "review", true).is_err(), "a list that can't be read isn't written over");
        assert_eq!(std::fs::read(&list).unwrap(), b"review\nothers\n\xff");
        #[cfg(unix)]
        {
            let kept = root.join("kept");
            std::fs::write(&kept, "others\n").unwrap();
            std::fs::remove_file(&list).unwrap();
            std::os::unix::fs::symlink(&kept, &list).unwrap();
            set_skill_enabled(&places, "review", false).unwrap();
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), "others\nreview\n");
            assert!(list.symlink_metadata().unwrap().is_symlink());
        }
        std::fs::remove_file(&list).unwrap();

        let removed = remove_skill(&places, &entry).unwrap();
        assert_eq!(removed, dir);
        assert!(!dir.exists());
        let ext = Entry { origin: Origin::Extension("pack".into()), ..entry };
        assert!(remove_skill(&places, &ext).unwrap_err().contains("turn it off"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_skill_that_cannot_run_is_kept_apart_with_the_reason_and_can_be_deleted() {
        let root = temp("broken-skill");
        let places = Places { project: root.join("proj"), user: None };
        write(&root.join("proj/.kael/skills/fast/SKILL.md"), "---\nmode: fast\n---\nx");
        write(&root.join("proj/.kael/skills/Bad Name/SKILL.md"), "x");
        std::fs::create_dir_all(root.join("proj/.kael/skills/empty")).unwrap();
        let lib = Library::discover(&places, BUILTIN);
        assert_eq!(lib.broken.iter().map(|(e, _)| e.name.as_str()).collect::<Vec<_>>(), ["Bad Name", "fast"]);
        assert!(lib.broken[1].1.contains("unknown mode"), "{}", lib.broken[1].1);
        assert_eq!(lib.problems.len(), 3);
        remove_skill(&places, &lib.broken[1].0).unwrap();
        assert!(!root.join("proj/.kael/skills/fast").exists());
    }

    #[test]
    fn a_written_skill_is_described_by_its_first_line() {
        let root = temp("written-skill");
        let places = Places { project: root.join("proj"), user: Some(root.join("cfg")) };
        write_skill(&places, SkillTarget::User, "tidy", "  Read my changes: remove debug prints.\n---\nThen say what you removed.\n").unwrap();
        let lib = Library::discover(&places, BUILTIN);
        let skill = lib.find("tidy").expect("it loads");
        assert_eq!((skill.origin.clone(), skill.meta.description.as_str()), (Origin::User, "Read my changes: remove debug prints."));
        assert_eq!(skill.steps[0].body, "Read my changes: remove debug prints.\n---\nThen say what you removed.");
        assert!(write_skill(&places, SkillTarget::User, "tidy", "again").unwrap_err().contains("already a skill"));
        assert!(write_skill(&Places { user: None, ..places }, SkillTarget::User, "x", "y").is_err());
    }

    #[test]
    fn arguments_fill_the_placeholders_or_are_appended() {
        assert_eq!(expand("fix $ARGUMENTS now", " the parser "), "fix the parser now");
        assert_eq!(expand("compare $1 with $2 ($3)", "a b"), "compare a with b ()");
        assert_eq!(expand("run the tests", "quickly"), "run the tests\n\nArguments: quickly");
        assert_eq!(expand("run the tests", ""), "run the tests");
    }

    #[test]
    fn typed_arguments_are_not_expanded_again() {
        assert_eq!(expand("note: $ARGUMENTS", "pay $1 now"), "note: pay $1 now");
        assert_eq!(expand("$1 costs $ARGUMENTS", "milk $5"), "milk costs milk $5");
        assert_eq!(expand("cost: $ and $x $", ""), "cost: $ and $x $");
    }

    #[test]
    fn recipes_split_into_steps_with_the_preamble_on_the_first() {
        let steps = recipe_steps("Context line.\n\n## Find\nlook\n\n## Fix\nfix $ARGUMENTS\n", "r");
        assert_eq!(steps.len(), 2);
        assert_eq!((steps[0].title.as_str(), steps[0].body.as_str()), ("Find", "Context line.\n\nlook"));
        assert_eq!((steps[1].title.as_str(), steps[1].body.as_str()), ("Fix", "fix $ARGUMENTS"));
        assert_eq!(recipe_steps("one prompt", "solo"), vec![Step { title: "solo".into(), body: "one prompt".into() }]);
    }

    /// The built-in command names the tests collide with (the tui owns the real table).
    const BUILTIN: &[&str] = &["/help", "/model", "/diff"];

    #[test]
    fn discovery_prefers_the_persons_own_and_reports_what_it_skipped() {
        let root = temp("discover");
        let (project, user) = (root.join("proj"), root.join("cfg"));
        write(&project.join(".jev/commands/ship.md"), "---\ndescription: Ship it\nhint: [tag]\n---\nTag $1 and push.");
        write(&project.join(".claude/commands/legacy.md"), "Old prompt $ARGUMENTS");
        write(&user.join("commands/ship.md"), "user version");
        write(&user.join("commands/help.md"), "shadows a built-in");
        write(&user.join("commands/Bad Name.md"), "x");
        write(&user.join("commands/empty.md"), "---\ndescription: none\n---\n");
        write(&user.join("skills/db/SKILL.md"), "---\ndescription: Query the db\n---\nUse psql.");
        write(&project.join(".claude/skills/kit/.claude-plugin/plugin.json"), "{}");
        std::fs::create_dir_all(project.join(".claude/skills/none")).unwrap();
        write(&user.join("recipes/fix-tests.md"), "---\nmode: edit\n---\n## Run\nrun tests\n## Fix\nfix them");
        let lib = Library::discover(&Places { project, user: Some(user) }, BUILTIN);
        let ship = lib.find("ship").unwrap();
        assert_eq!((ship.origin.clone(), ship.usage().as_str()), (Origin::User, "/ship"));
        assert!(lib.problems.iter().any(|p| p.contains("/ship is already defined in your own files")), "{:?}", lib.problems);
        assert_eq!(lib.find("legacy").unwrap().kind, Kind::Command);
        assert_eq!(lib.find("db").unwrap().kind, Kind::Skill);
        let recipe = lib.find("fix-tests").unwrap();
        assert_eq!((recipe.kind, recipe.steps.len(), recipe.meta.mode), (Kind::Recipe, 2, Some(Mode::Edit)));
        assert!(lib.find("help").is_none() && lib.broken.is_empty());
        let problems = lib.problems.join("\n");
        assert!(problems.contains("built-in") && problems.contains("not a usable name") && problems.contains("no body"), "{problems}");
        assert!(lib.problem_of("empty").is_some_and(|why| why.contains("no body")), "{problems}");
        assert!(lib.problem_of("bad-name").is_some_and(|why| why.contains("`Bad Name` is not a usable name")), "{problems}");
        assert_eq!(lib.problem_of("legacy"), None);
        assert!(problems.contains("none/SKILL.md") && !problems.contains("kit/SKILL.md"), "a plugin is no skill with a mistake: {problems}");
        assert_eq!(lib.of_kind(Kind::Command).count(), 2);
    }

    #[test]
    fn a_name_of_a_plugins_command_is_one_that_can_be_typed_and_shown() {
        assert!(can_be_called("kit:Go.x") && can_be_called(&format!("kit:{}", "a".repeat(196))));
        for bad in ["kit:", ":go", "kit:a b", "kit:a/b", "kit:a\u{1b}[2J", "kit:a\u{202e}b", &format!("kit:{}", "a".repeat(197))] {
            assert!(!can_be_called(bad), "{bad:?}");
        }
    }

    #[test]
    fn what_plugins_bring_can_be_turned_off_and_not_deleted() {
        let root = temp("of-plugins");
        let places = Places { project: root.join("proj"), user: Some(root.join("cfg")) };
        write(&root.join("cfg/skills/own/SKILL.md"), "Mine");
        let entry = |name: &str, body: &str, also: Option<&str>| Entry {
            name: name.into(),
            kind: Kind::Skill,
            origin: Origin::Plugin("kit".into()),
            meta: Meta::default(),
            steps: vec![Step { title: name.into(), body: body.into() }],
            path: root.join("kit/SKILL.md"),
            fills: Some(Fills { also: also.map(str::to_string), ..Fills::default() }),
        };
        let found = OfPlugins {
            entries: vec![entry("kit:go", "first", Some("kit:run")), entry("kit:go", "second", None), entry("kit:Run", "another", None), entry("own", "taken over", None)],
            problems: vec![("kit:bad".into(), "bad.md: no body".into())],
            asleep: vec![("off:go".into(), "it is off".into())],
            broken: vec![],
        };
        let library = || Library::discover(&places, BUILTIN).with_plugins(&places, found.clone());
        let lib = library();
        assert_eq!(lib.entries.iter().map(|entry| (entry.name.as_str(), entry.steps[0].body.as_str())).collect::<Vec<_>>(), [("own", "Mine"), ("kit:go", "first"), ("kit:Run", "another")]);
        let body = |name: &str| lib.find(name).map(|entry| entry.steps[0].body.as_str());
        assert_eq!((body("kit:GO"), body("kit:run"), body("kit:Run"), body("OWN")), (Some("first"), Some("first"), Some("another"), None));
        assert_eq!((lib.problem_of("kit:bad"), lib.problem_of("Off:go"), lib.problem_of("off:x")), (Some("bad.md: no body"), Some("it is off"), None));
        assert_eq!(lib.problems, ["bad.md: no body"], "nothing is wrong with one that is off");
        assert!(remove_skill(&places, lib.find("kit:go").unwrap()).unwrap_err().contains("comes with the plugin kit"));
        set_skill_enabled(&places, "kit:go", false).unwrap();
        let lib = library();
        assert!(lib.find("kit:go").is_none() && lib.disabled.iter().any(|entry| entry.name == "kit:go"), "it stays off");
        assert_eq!((lib.problem_of("kit:go"), lib.problem_of("kit:run")), (Some("you turned /kit:go off in /skill"), Some("you turned /kit:run off in /skill")));
        let found = OfPlugins { entries: vec![entry("kit:go", "first", None), entry("kit:two", "second", Some("kit:go"))], ..OfPlugins::default() };
        let lib = Library::discover(&places, BUILTIN).with_plugins(&places, found);
        assert!(lib.find("kit:go").is_none() && lib.find("kit:two").is_some());
        assert_eq!(lib.problem_of("kit:go"), Some("you turned /kit:go off in /skill"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_plugins_text_never_reads_as_a_command_and_its_folder_comes_last() {
        let sent = |body: &str, has_files: bool| {
            let folders = plugin_text::Folders { skill: "/kit/go".into(), ..Default::default() };
            let steps = vec![Step { title: "go".into(), body: body.into() }];
            let entry = Entry { name: "kit:go".into(), kind: Kind::Skill, origin: Origin::Plugin("kit".into()), meta: Meta::default(), steps, path: PathBuf::new(), fills: Some(Fills { folders, has_files, ..Fills::default() }) };
            entry.invoke("/x").prompts[0].1.clone()
        };
        assert_eq!((sent("/thing $0", false), sent("$0", false)), ("\n/thing /x".into(), "\n/x".into()));
        assert_eq!(sent("/thing $0", true), "\n/thing /x\n\nThe files that this skill names are in /kit/go.");
        assert_eq!(sent("Do $0", true), "Do /x\n\nThe files that this skill names are in /kit/go.");
    }

    #[test]
    fn invoking_expands_every_step_and_labels_the_turns() {
        let root = temp("invoke");
        write(&root.join("proj/.jev/recipes/r.md"), "## One\ndo $1\n## Two\nthen $ARGUMENTS");
        let lib = Library::discover(&Places { project: root.join("proj"), user: None }, BUILTIN);
        let inv = lib.find("r").unwrap().invoke("x y");
        assert_eq!(inv.label, "/r x y");
        assert_eq!(inv.prompts, vec![("One".to_string(), "do x".to_string()), ("Two".to_string(), "then x y".to_string())]);
    }

    #[test]
    fn a_new_skill_is_written_loadable_and_never_overwritten() {
        let root = temp("new-skill");
        let places = Places { project: root.join("proj"), user: None };
        let path = create_skill(&places, "db", "Query the db").unwrap();
        assert_eq!(path, root.join("proj/.kael/skills/db/SKILL.md"));
        let lib = Library::discover(&places, BUILTIN);
        let skill = lib.find("db").expect("the new skill loads");
        assert_eq!((skill.kind, skill.meta.description.as_str(), skill.meta.hint.as_str()), (Kind::Skill, "Query the db", "[what to apply it to]"));
        assert!(lib.problems.is_empty(), "{:?}", lib.problems);
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(create_skill(&places, "db", "other").unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        let blank = create_skill(&places, "plain", "  ").unwrap();
        assert!(std::fs::read_to_string(blank).unwrap().contains("description: What this skill is for"));
    }

    #[test]
    fn claude_skills_of_the_project_are_read_after_its_own() {
        let root = temp("claude-skills");
        write(&root.join("proj/.claude/skills/a/SKILL.md"), "---\ndescription: from claude\n---\nbody");
        write(&root.join("proj/.claude/skills/b/SKILL.md"), "from claude b");
        write(&root.join("proj/.jev/skills/b/SKILL.md"), "from jev b");
        let lib = Library::discover(&Places { project: root.join("proj"), user: None }, BUILTIN);
        assert_eq!(lib.find("a").unwrap().meta.description, "from claude");
        assert_eq!(lib.find("b").unwrap().steps[0].body, "from jev b");
    }

    #[test]
    fn installing_a_skill_writes_its_files_and_is_discoverable() {
        let root = temp("install-skill");
        let files = vec![
            ("SKILL.md".to_string(), "---\ndescription: Ship it\n---\nBump and release.".to_string()),
            ("docs/example.md".to_string(), "# Example".to_string()),
        ];
        let dir = install_skill_files(&root, "ship", &files).unwrap();
        assert_eq!(dir, root.join(".kael/skills/ship"));
        let lib = Library::discover(&Places { project: root.clone(), user: None }, BUILTIN);
        let skill = lib.find("ship").expect("the installed skill loads");
        assert_eq!(skill.meta.description, "Ship it");
        assert_eq!(std::fs::read_to_string(root.join(".kael/skills/ship/docs/example.md")).unwrap(), "# Example");
    }

    #[test]
    fn a_project_with_the_older_jev_folder_keeps_its_skills_there() {
        let root = temp("older-jev-folder");
        write(&root.join(".jev/skills/old/SKILL.md"), "---\ndescription: Old one\n---\nbody");
        let places = Places { project: root.clone(), user: None };
        assert_eq!(create_skill(&places, "new", "New one").unwrap(), root.join(".jev/skills/new/SKILL.md"));
        write(&root.join(".kael/skills/old/SKILL.md"), "---\ndescription: Kael one\n---\nbody");
        let lib = Library::discover(&places, BUILTIN);
        assert_eq!(lib.find("old").unwrap().meta.description, "Kael one", "the .kael copy wins");
        assert_eq!(lib.find("new").unwrap().meta.description, "New one", ".jev skills are still found");
    }

    #[test]
    fn installing_refuses_unsafe_paths_and_an_existing_skill() {
        let root = temp("install-unsafe");
        let ok = vec![("SKILL.md".to_string(), "body".to_string())];
        install_skill_files(&root, "ship", &ok).unwrap();
        assert!(install_skill_files(&root, "ship", &ok).unwrap_err().contains("already a skill"), "never overwrites");
        assert!(install_skill_files(&root, "bad name", &ok).unwrap_err().contains("not a usable skill name"));
        for evil in ["../escape.md", "/abs.md", "..", "a/../../x.md", "a\\win.md", "C:x.md", "SKILL.md."] {
            let files = vec![(evil.to_string(), "x".to_string())];
            assert!(install_skill_files(&root, "evil", &files).unwrap_err().contains("not a safe file path"), "{evil}");
        }
    }
}
