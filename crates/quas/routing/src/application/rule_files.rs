//! Reading the user's routing rule files.

use std::path::{Path, PathBuf};

use crate::domain::user_rules::{RuleError, Rules};

/// The user's file, then the project's; later rules apply after earlier ones. A file that
/// is missing or unreadable adds nothing, and the second is one of the errors.
pub fn load(state_dir: Option<&Path>, project: &Path) -> (Rules, Vec<RuleError>) {
    let (texts, problems) = read(state_dir, project, &[]);
    let (rules, mut errors) = parse(&texts);
    errors.extend(problems.into_iter().map(|message| RuleError { line: 0, message }));
    (rules, errors)
}

/// The files' texts, with where each is.
pub type Texts = Vec<(PathBuf, String)>;

/// The rules `texts` hold together.
pub fn parse(texts: &Texts) -> (Rules, Vec<RuleError>) {
    Rules::parse_files(texts.iter().map(|(_, text)| text.as_str()))
}

/// Whether there is a link at `path`: what it leads to may be gone, as in a folder that isn't
/// mounted now, but someone meant what it said.
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The texts of the files there are, and which of them couldn't be read. Such a file counts as it
/// did in `was`, when it was read last: it never lifts a rule, nor hides the other file's.
pub fn read(state_dir: Option<&Path>, project: &Path, was: &[(PathBuf, String)]) -> (Texts, Vec<String>) {
    let (mut texts, mut problems) = (Vec::new(), Vec::new());
    for path in Rules::file_paths(state_dir, project, &|p| std::fs::symlink_metadata(p).is_ok()) {
        match kael_shared::application::file_of_anybody::read_to_string(&path) {
            Ok(text) => texts.push((path, text)),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) && !is_link(&path) => {}
            Err(e) => {
                problems.push(format!("{} is left out: {e}", path.display()));
                texts.extend(was.iter().find(|(p, _)| *p == path).cloned());
            }
        }
    }
    (texts, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_load_user_then_project() {
        let base = std::env::temp_dir().join(format!("jev-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (state, project) = (base.join("state"), base.join("proj"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(project.join(".jev")).unwrap();
        std::fs::write(state.join("routing.rules"), "avoid grok\n").unwrap();
        std::fs::write(project.join(".jev/routing.rules"), "prefer codex\nbad\n").unwrap();
        let (r, errors) = load(Some(&state), &project);
        assert_eq!(r.lines().collect::<Vec<_>>(), vec!["avoid grok", "prefer codex"], "a project's older .jev rules still apply");
        assert_eq!(errors.len(), 1);
        std::fs::create_dir_all(project.join(".kael")).unwrap();
        std::fs::write(project.join(".kael/routing.rules"), "prefer claude\n").unwrap();
        let (r, _) = load(Some(&state), &project);
        assert_eq!(r.lines().collect::<Vec<_>>(), vec!["avoid grok", "prefer claude"], "the .kael file wins");
        std::fs::File::create(project.join(".kael/routing.rules")).unwrap().set_len(17 << 20).unwrap();
        let (r, errors) = load(Some(&state), &project);
        assert_eq!(r.lines().collect::<Vec<_>>(), vec!["avoid grok"]);
        assert!(errors.len() == 1 && errors[0].line == 0 && errors[0].message.contains(".kael/routing.rules is left out: it is larger"), "{errors:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_file_that_cant_be_read_hides_no_rule_and_keeps_what_it_said() {
        let base = std::env::temp_dir().join(format!("kael-rules-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (state, project) = (base.join("state"), base.join("proj"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(project.join(".kael")).unwrap();
        std::fs::write(state.join("routing.rules"), "avoid grok\n").unwrap();
        std::fs::write(project.join(".kael/routing.rules"), "prefer codex\n").unwrap();
        let (was, _) = read(Some(&state), &project, &[]);
        std::fs::write(project.join(".kael/routing.rules"), [0xff, 0xfe]).unwrap();
        std::fs::write(state.join("routing.rules"), "avoid deepseek\n").unwrap();
        let lines = |texts: &Texts| parse(texts).0.lines().map(String::from).collect::<Vec<_>>();
        let (now, problems) = read(Some(&state), &project, &was);
        assert_eq!((lines(&now), problems.len()), (vec!["avoid deepseek".to_string(), "prefer codex".to_string()], 1));
        assert_eq!(lines(&read(Some(&state), &project, &[]).0), ["avoid deepseek"]);
        let _ = std::fs::remove_dir_all(&base);
    }
}
