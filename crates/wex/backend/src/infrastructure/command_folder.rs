//! Where an agent's command runs, when it says so: a rule judges a command as run in the project,
//! so a request for one that runs in another folder names that folder.

use std::path::{Component, Path, PathBuf};

use kael_approval::domain::grantable::strip_home_prefix;
use serde_json::{json, Value};

/// Puts `folder`, where a command runs, into its `input`, unless that is the `project` itself.
/// Returns the folder when it is outside the project: the path the call is asked about for. A
/// relative folder is taken from the project, where the agent's session is open, and `~` is the
/// person's home.
pub(super) fn name_folder(input: &mut Value, folder: &str, project: &Path) -> Option<String> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let at_home = strip_home_prefix(folder).and_then(|rest| Some(home?.join(rest).to_string_lossy().into_owned()));
    let folder = at_home.as_deref().unwrap_or(folder);
    let real = |dir: &Path| std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let place = real(&project.join(folder));
    let project = real(project);
    if place == project || kael_approval::domain::grantable::normalize_path(&place) == project {
        return None;
    }
    let outside = !place.starts_with(&project) || place.components().any(|part| part == Component::ParentDir);
    let named = if Path::new(folder).is_absolute() { PathBuf::from(folder) } else { place };
    let named = named.to_string_lossy().into_owned();
    input["folder"] = json!(named);
    outside.then_some(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_folder_is_named_and_one_outside_blocks() {
        let named = |folder: &str, project: &str| {
            let mut input = json!({"command": "ls"});
            let blocked = name_folder(&mut input, folder, Path::new(project));
            (input["folder"].as_str().map(String::from), blocked)
        };
        for same in ["/no/such/app", "/no/such/app/", "/no/such/app/.", "/no/such/app/src/..", "."] {
            assert_eq!(named(same, "/no/such/app"), (None, None), "{same}");
        }
        let norm = |(a, b): (Option<String>, Option<String>)| (a.map(|s| s.replace('\\', "/")), b.map(|s| s.replace('\\', "/")));
        assert_eq!(norm(named("/no/such/app/src", "/no/such/app")), (Some("/no/such/app/src".into()), None));
        assert_eq!(norm(named("src", "/no/such/app")), (Some("/no/such/app/src".into()), None));
        for outside in ["/etc", "/no/such/app2", "/no/such", "/no/such/app/../other"] {
            assert_eq!(norm(named(outside, "/no/such/app")), (Some(outside.into()), Some(outside.into())), "{outside}");
        }
        assert!(named("..", "/no/such/app").1.is_some());
        let at_home = named("~/other", "/no/such/app").1.expect("outside").replace('\\', "/");
        assert!(at_home.ends_with("/other") && !at_home.contains('~'), "{at_home}");
    }
}
