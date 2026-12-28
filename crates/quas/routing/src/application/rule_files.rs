//! Reading the user's routing rule files.

use std::io::ErrorKind;
use std::path::Path;

use crate::domain::user_rules::{RuleError, Rules};

/// The user's file, then the project's; later rules apply after earlier ones. A file that
/// is missing or unreadable adds nothing, and the second is one of the errors.
pub fn load(state_dir: Option<&Path>, project: &Path) -> (Rules, Vec<RuleError>) {
    let (mut texts, mut unread) = (Vec::new(), Vec::new());
    for path in Rules::file_paths(state_dir, project, &|p| std::fs::symlink_metadata(p).is_ok()) {
        match kael_shared::application::file_of_anybody::read_to_string(&path) {
            Ok(text) => texts.push(text),
            Err(why) if matches!(why.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(why) => unread.push(RuleError { line: 0, message: format!("{} is left out: {why}", path.display()) }),
        }
    }
    let (rules, errors) = Rules::parse_files(texts.iter().map(String::as_str));
    (rules, unread.into_iter().chain(errors).collect())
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
        assert!(errors.len() == 1 && errors[0].line == 0 && errors[0].message.replace('\\', "/").contains(".kael/routing.rules is left out: it is larger"), "{errors:?}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
