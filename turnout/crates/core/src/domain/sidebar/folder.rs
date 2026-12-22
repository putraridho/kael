//! What to call a folder: its own name, with as much of the path before it as it takes to tell
//! it from another folder of the same name.

use std::collections::HashMap;

/// A folder's name in the list, in two parts so that a narrow panel can shorten the first and
/// keep the second whole.
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct Label {
    /// The folders above it that tell it apart ("client/"); empty when its name is enough.
    pub above: String,
    /// Its own name ("api").
    pub name: String,
}

impl Label {
    /// Both parts as one ("client/api").
    pub fn full(&self) -> String {
        format!("{}{}", self.above, self.name)
    }
}

/// `path` without the slash at its end, so one folder is never two.
pub fn tidy(path: &str) -> &str {
    let bare = path.trim_end_matches(['/', '\\']);
    if bare.is_empty() {
        path
    } else {
        bare
    }
}

/// The parts of a path, the last one first.
fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .rev()
        .collect()
}

/// The names of `folders`, each no longer than it takes to be the only one of its name.
pub fn labels<'a>(folders: impl IntoIterator<Item = &'a str>) -> HashMap<String, Label> {
    let mut paths: Vec<&str> = folders.into_iter().map(tidy).collect();
    paths.sort_unstable();
    paths.dedup();
    let split: Vec<Vec<&str>> = paths.iter().map(|p| parts(p)).collect();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, p) in split.iter().enumerate() {
        by_name.entry(p.first().copied().unwrap_or("")).or_default().push(i);
    }
    let shared = |a: &[&str], b: &[&str]| a.iter().zip(b).take_while(|(x, y)| x == y).count();
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let own = &split[i];
            let Some(name) = own.first() else {
                let label = Label {
                    above: String::new(),
                    name: (*path).to_owned(),
                };
                return ((*path).to_owned(), label);
            };
            let twins = by_name.get(name).map_or(&[][..], Vec::as_slice);
            let common = twins
                .iter()
                .filter(|&&j| j != i)
                .map(|&j| shared(own, &split[j]))
                .max()
                .unwrap_or(0);
            // One part more than it shares with the folder most like it, if it has one more.
            let need = (common + 1).clamp(1, own.len());
            let above = if common == 0 {
                String::new()
            } else {
                own[1..need].iter().rev().map(|p| format!("{p}/")).collect()
            };
            let label = Label {
                above,
                name: (*name).to_owned(),
            };
            ((*path).to_owned(), label)
        })
        .collect()
}

/// `path` with as many of its first folders left out as it takes to fit: its end is what tells
/// it from others. A last name that doesn't fit by itself is left whole.
pub fn shortened(path: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(path) {
        return path.to_owned();
    }
    let mut last = path.to_owned();
    for (i, _) in path.char_indices().filter(|(i, c)| *i > 0 && matches!(c, '/' | '\\')) {
        last = format!("\u{2026}{}", &path[i..]);
        if fits(&last) {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(folders: &[&str], of: &str) -> String {
        labels(folders.iter().copied())
            .get(of)
            .map(Label::full)
            .unwrap_or_default()
    }

    #[test]
    fn a_folder_goes_by_its_own_name() {
        assert_eq!(full(&["/w/kael", "/w/site"], "/w/kael"), "kael");
        assert_eq!(full(&["C:\\code\\app"], "C:\\code\\app"), "app");
    }

    #[test]
    fn folders_of_one_name_show_what_sets_them_apart() {
        let two = ["/w/client/api", "/w/internal/api", "/w/kael"];
        assert_eq!(full(&two, "/w/client/api"), "client/api");
        assert_eq!(full(&two, "/w/internal/api"), "internal/api");
        assert_eq!(full(&two, "/w/kael"), "kael");
    }

    #[test]
    fn no_folder_shows_more_of_its_path_than_it_needs() {
        let three = ["/a/x/one/api", "/a/y/one/api", "/a/z/two/api"];
        assert_eq!(full(&three, "/a/x/one/api"), "x/one/api");
        assert_eq!(full(&three, "/a/y/one/api"), "y/one/api");
        assert_eq!(full(&three, "/a/z/two/api"), "two/api");
    }

    #[test]
    fn a_folder_inside_the_other_ones_path_keeps_what_it_has() {
        let two = ["/api", "/w/api"];
        assert_eq!(full(&two, "/api"), "api");
        assert_eq!(full(&two, "/w/api"), "w/api");
    }

    #[test]
    fn a_slash_at_the_end_makes_no_second_folder() {
        let l = labels(["/w/api/", "/w/api"]);
        assert_eq!(l.len(), 1);
        assert_eq!(l.get("/w/api").map(Label::full).as_deref(), Some("api"));
    }

    #[test]
    fn a_long_path_keeps_its_end_and_is_cut_between_folders() {
        let at = |n: usize| shortened("~/work/client/api", |s| s.chars().count() <= n);
        assert_eq!(at(17), "~/work/client/api");
        assert_eq!(at(16), "\u{2026}/client/api");
        assert_eq!(at(12), "\u{2026}/client/api");
        assert_eq!(at(11), "\u{2026}/api");
        assert_eq!(at(2), "\u{2026}/api");
        assert_eq!(shortened("api", |_| false), "api");
    }

    #[test]
    fn the_root_has_a_name_too() {
        assert_eq!(full(&["/"], "/"), "/");
        assert_eq!(full(&[], "/"), "");
    }
}
