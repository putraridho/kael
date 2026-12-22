//! Whether the computer itself asks for less motion: "Reduce motion" on a Mac, "Animation
//! effects" off on Windows, animations off on a GNOME desktop. Read by asking the system's own
//! settings program, so it runs off the UI thread.

use std::process::{Command, Stdio};

/// Whether the computer asks for less motion; `false` when it doesn't say.
pub fn reduced() -> bool {
    if cfg!(target_os = "macos") {
        ask("defaults", &["read", "com.apple.universalaccess", "reduceMotion"])
            .is_some_and(|said| mac(&said))
    } else if cfg!(windows) {
        ask("reg", &["query", r"HKCU\Control Panel\Desktop", "/v", "UserPreferencesMask"])
            .is_some_and(|said| windows(&said))
    } else {
        ask("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"])
            .is_some_and(|said| gnome(&said))
    }
}

/// What `program` prints, or nothing when it isn't there or fails.
fn ask(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    quiet(&mut command);
    let out = command.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Keeps a console window from showing for the moment the program runs.
#[cfg(windows)]
fn quiet(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn quiet(_: &mut Command) {}

/// `1` when Reduce motion is on.
fn mac(said: &str) -> bool {
    matches!(said.trim(), "1" | "true")
}

/// The preference bits as hex, `9E1E078012000000`: the fifth byte's second bit is on while
/// Windows animates controls.
fn windows(said: &str) -> bool {
    said.split_whitespace()
        .last()
        .and_then(|hex| hex.get(8..10))
        .and_then(|byte| u8::from_str_radix(byte, 16).ok())
        .is_some_and(|byte| byte & 0x02 == 0)
}

/// `false` when animations are off.
fn gnome(said: &str) -> bool {
    said.trim() == "false"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_mac_says() {
        assert!(mac("1\n"));
        assert!(!mac("0\n"));
        assert!(!mac(""));
    }

    #[test]
    fn reads_what_windows_says() {
        let said = |bits: &str| {
            format!("\r\nHKEY_CURRENT_USER\\Control Panel\\Desktop\r\n    UserPreferencesMask    REG_BINARY    {bits}\r\n\r\n")
        };
        assert!(!windows(&said("9E1E078012000000")));
        assert!(windows(&said("9012038010000000")));
        assert!(!windows("nothing here"));
    }

    #[test]
    fn reads_what_gnome_says() {
        assert!(gnome("false\n"));
        assert!(!gnome("true\n"));
    }

    #[test]
    fn a_program_that_is_not_there_says_nothing() {
        assert_eq!(ask("turnout-no-such-program", &[]), None);
    }
}
