//! The saved provider switches: a short list of names shared by
//! every `kael` and `delegate_mcp` process, replaced whole so a crash never leaves half a name.

use std::path::Path;

use crate::domain::switches::{ModelSwitches, Switches};


/// What is saved; a missing or unreadable file means every provider is on.
pub fn load(path: &Path) -> Switches {
    std::fs::read_to_string(path).map(|text| Switches::parse(&text)).unwrap_or_default()
}

/// Write `switches`, replacing the file whole.
pub fn save(path: &Path, switches: &Switches) -> std::io::Result<()> {
    kael_shared::infrastructure::private_file::write_atomic(path, &switches.render())
}

/// What is saved; a missing or unreadable file means every model is on.
pub fn load_models(path: &Path) -> ModelSwitches {
    std::fs::read_to_string(path).map(|text| ModelSwitches::parse(&text)).unwrap_or_default()
}

/// Write `switches`, replacing the file whole.
pub fn save_models(path: &Path, switches: &ModelSwitches) -> std::io::Result<()> {
    kael_shared::infrastructure::private_file::write_atomic(path, &switches.render())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::ProviderId;

    #[test]
    fn a_saved_switch_reads_back_and_no_file_is_everything_on() {
        let dir = std::env::temp_dir().join(format!("kael-switches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("providers-off");
        assert_eq!(load(&path), Switches::default());
        let mut s = Switches::default();
        s.set(ProviderId::Grok, false);
        save(&path, &s).unwrap();
        assert!(load(&path).is_off(ProviderId::Grok));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
