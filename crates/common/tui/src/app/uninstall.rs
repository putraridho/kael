//! `/uninstall` and `kael uninstall`: remove the programs an installer wrote and the
//! orchestrate mod (`kael-orchestrate`, or `jev-orchestrate` from before the rename), and
//! nothing else.
//!
//! The files are the seven programs beside the running `kael`, under their names and their older
//! `jev-*` ones, and the mod under the data folder; they are the same names the installers use
//! ([`release_update::PROGRAMS`], [`release_update::OLD_PROGRAMS`]). Settings,
//! the API key, sessions and the audit log stay, because removing them is not what "uninstall
//! the program" means and someone may install it again. A copy a native package installed
//! belongs to the package manager, so it is never deleted here: the plan names the command that
//! removes it instead.

use std::path::{Path, PathBuf};

use crate::app::release_update;

/// What `/uninstall` would remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The folder the programs are in.
    pub dir: PathBuf,
    /// The programs and stale `.<name>.new` / `.<name>.old` files that exist.
    pub files: Vec<PathBuf>,
    /// The orchestrate mod folders that exist: the current one and the one from before the rename.
    pub mods: Vec<PathBuf>,
    /// The native package (`deb`, `rpm`, `pkg`, `msi`) that owns this copy, if one does.
    pub package: Option<String>,
}

/// What an uninstall removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The files removed.
    pub removed: Vec<PathBuf>,
    /// Whether a mod folder was removed.
    pub mods_removed: bool,
    /// On Windows, the running `kael.exe`, which can only be removed after it exits.
    pub running_left: Option<PathBuf>,
}

/// The command that removes a copy a native package installed.
pub fn package_command(kind: &str) -> String {
    match kind {
        "deb" => "sudo apt-get remove kael".into(),
        "rpm" => "sudo dnf remove kael (or yum / zypper remove kael)".into(),
        "pkg" => "sudo rm -f /usr/local/bin/kael /usr/local/bin/jev-code /usr/local/bin/{kael,jev}-{ask,delegate-mcp,chat,gateway,grep,claude} && sudo pkgutil --forget dev.jev.code".into(),
        "msi" => "Settings > Apps > Kael > Uninstall".into(),
        other => format!("your package manager (the .{other} package)"),
    }
}

/// Look at the running install and decide what `/uninstall` would remove.
pub fn plan() -> Result<Plan, String> {
    let dir = release_update::install_dir()?;
    let mods = [release_update::mods_dir().map(|d| d.join(release_update::MOD)), release_update::old_mods_dir().map(|d| d.join(release_update::OLD_MOD))];
    plan_at(&dir, release_update::package_kind(&dir), &mods.into_iter().flatten().collect::<Vec<_>>())
}

/// [`plan`] for a folder, its package kind and the mod folders that may exist: pure over the
/// files that exist, so a test can use a scratch folder.
pub fn plan_at(dir: &Path, package: Option<String>, mod_folders: &[PathBuf]) -> Result<Plan, String> {
    if let Some(kind) = package {
        return Ok(Plan { dir: dir.to_path_buf(), files: Vec::new(), mods: Vec::new(), package: Some(kind) });
    }
    let platform = release_update::Platform::detect()
        .ok_or_else(|| format!("there is no Kael build for {}-{}", std::env::consts::OS, std::env::consts::ARCH))?;
    let mut files = Vec::new();
    for name in platform.files().into_iter().chain(platform.old_files()) {
        for candidate in [name.clone(), format!(".{name}.new"), format!(".{name}.old")] {
            let path = dir.join(candidate);
            if std::fs::symlink_metadata(&path).is_ok() {
                files.push(path);
            }
        }
    }
    let mods: Vec<PathBuf> = mod_folders.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).cloned().collect();
    if files.is_empty() && mods.is_empty() {
        return Err(format!(
            "no installed Kael programs were found in {}; run /uninstall from the installed kael, or run scripts/install.sh --uninstall",
            dir.display()
        ));
    }
    Ok(Plan { dir: dir.to_path_buf(), files, mods, package: None })
}

/// Remove what `plan` listed. The running program is left on Windows (its file is locked) and
/// named in [`Outcome::running_left`].
pub fn apply(plan: &Plan) -> Result<Outcome, String> {
    if let Some(kind) = &plan.package {
        return Err(format!("this copy of Kael came from the .{kind} package; remove it with: {}", package_command(kind)));
    }
    let running = std::env::current_exe().ok();
    let mut outcome = Outcome { removed: Vec::new(), mods_removed: false, running_left: None };
    let mut errors = Vec::new();
    for file in &plan.files {
        if cfg!(windows) && running.as_deref().is_some_and(|exe| same_file(exe, file)) {
            outcome.running_left = Some(file.clone());
            continue;
        }
        match std::fs::remove_file(file) {
            Ok(()) => outcome.removed.push(file.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(format!("could not remove {}: {e}", file.display())),
        }
    }
    for mods in &plan.mods {
        match std::fs::remove_dir_all(mods) {
            Ok(()) => outcome.mods_removed = true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(format!("could not remove {}: {e}", mods.display())),
        }
    }
    if errors.is_empty() { Ok(outcome) } else { Err(errors.join("; ")) }
}

/// Whether two paths name the same file, resolving links.
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-uninstall-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn it_lists_the_programs_and_stale_files_and_leaves_a_package_to_its_manager() {
        let dir = scratch("plan");
        let names = release_update::Platform::detect().unwrap().files();
        for name in &names {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join(format!(".{}.new", names[0])), b"x").unwrap();
        let folders = [dir.join("mods/kael-orchestrate"), dir.join("old-mods/jev-orchestrate")];
        std::fs::create_dir_all(&folders[0]).unwrap();
        let plan = plan_at(&dir, None, &folders).unwrap();
        assert_eq!(plan.files.len(), names.len() + 1);
        assert_eq!(plan.mods, vec![folders[0].clone()], "only the mod folders that exist");
        assert!(plan.package.is_none());

        let owned = plan_at(&dir, Some("deb".into()), &folders).unwrap();
        assert_eq!(owned.package.as_deref(), Some("deb"));
        assert!(owned.files.is_empty() && owned.mods.is_empty());
        assert!(apply(&owned).unwrap_err().contains("apt-get remove"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn applying_removes_only_the_planned_files_and_the_mod() {
        let dir = scratch("apply");
        let names = release_update::Platform::detect().unwrap().files();
        for name in &names {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join("keep.txt"), b"x").unwrap();
        let folders = [dir.join("mods/kael-orchestrate"), dir.join("old-mods/jev-orchestrate")];
        for folder in &folders {
            std::fs::create_dir_all(folder).unwrap();
        }
        let plan = plan_at(&dir, None, &folders).unwrap();
        let outcome = apply(&plan).unwrap();
        assert_eq!(outcome.removed.len(), names.len());
        assert!(!dir.join(&names[0]).exists());
        assert!(dir.join("keep.txt").exists(), "an unrelated file is kept");
        assert!(outcome.mods_removed && folders.iter().all(|f| !f.exists()), "the mod under both names");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_older_names_go_too_whether_links_or_files() {
        let dir = scratch("old");
        let platform = release_update::Platform::detect().unwrap();
        for name in platform.files() {
            std::fs::write(dir.join(&name), b"x").unwrap();
        }
        for (old, new) in platform.old_files().iter().zip(platform.files()) {
            std::os::unix::fs::symlink(new, dir.join(old)).unwrap();
        }
        let plan = plan_at(&dir, None, &[]).unwrap();
        assert_eq!(plan.files.len(), 2 * release_update::PROGRAMS.len());
        apply(&plan).unwrap();
        assert!(std::fs::symlink_metadata(dir.join("jev-code")).is_err() && std::fs::symlink_metadata(dir.join("kael")).is_err());

        std::fs::write(dir.join("jev-code"), b"an install of 1.58").unwrap();
        let plan = plan_at(&dir, None, &[]).unwrap();
        assert_eq!(plan.files, vec![dir.join("jev-code")], "an older install alone is still found");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_with_no_programs_is_refused() {
        let dir = scratch("empty");
        assert!(plan_at(&dir, None, &[]).unwrap_err().contains("no installed Kael"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn package_commands_name_each_package_manager() {
        assert!(package_command("deb").contains("apt-get"));
        assert!(package_command("rpm").contains("dnf"));
        assert!(package_command("pkg").contains("pkgutil"));
        assert!(package_command("msi").contains("Apps"));
    }
}
