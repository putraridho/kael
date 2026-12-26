use super::*;

fn seen(add: impl FnOnce(&mut FilesSeen)) -> FilesSeen {
    let mut files = FilesSeen::default();
    add(&mut files);
    files
}

#[test]
fn a_written_text_names_only_what_looks_like_a_path() {
    let files = seen(|files| files.content(".env\ntarget/\nimport secrets\nopen(\"ops/key.yml\") load('.env.local')"));
    let named: Vec<&str> = files.named().collect();
    assert!(named.contains(&"target/") && named.contains(&"ops/key.yml") && named.contains(&".env.local"), "{named:?}");
    assert!(!named.contains(&".env") && !named.contains(&"secrets"), "{named:?}");
}

#[test]
fn a_path_is_also_named_from_the_folder_it_was_used_in() {
    let files = seen(|files| files.path("live/a key.yml", &["ops".into()]));
    assert_eq!(files.named().collect::<Vec<_>>(), ["live/a key.yml", "ops/live/a key.yml"]);
    let files = seen(|files| files.path("/etc/x", &["ops".into()]));
    assert_eq!(files.named().collect::<Vec<_>>(), ["/etc/x"]);
}

#[test]
fn a_turn_with_too_many_files_can_have_read_any() {
    let mut files = seen(|files| (0..=MOST).for_each(|n| files.name(&format!("f{n}"))));
    files.keep_the_most();
    assert_eq!(files.named().count(), MOST);
    assert_eq!(files.untold().map(|(path, _)| path).collect::<Vec<_>>(), [ANY_PATH]);
}

#[test]
fn a_link_is_named_by_what_it_leads_to_too() {
    let mut files = seen(|files| files.path("notes.yml", &[]));
    files.follow_links(|path| (path == "notes.yml").then(|| "secrets/prod.yml".into()));
    assert_eq!(files.named().collect::<Vec<_>>(), ["notes.yml", "secrets/prod.yml"]);
}
