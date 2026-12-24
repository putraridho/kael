//! What `/verify` chooses: whether a turn's changes are checked, and with what.

/// How a turn that changed files is checked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VerifyMode {
    /// Never run a check; `/verify off`.
    Off,
    /// Run the project's cheapest check (`cargo check`, `npm test`, `pytest -x`), found from
    /// its manifests, after a turn that changed files. The default.
    #[default]
    Auto,
    /// Run this command in the project folder after a turn that changed files.
    Command(String),
}

impl VerifyMode {
    /// The argument of `/verify`: `off`, `auto`, or a command.
    /// The old switch words keep working: `on` is `auto`.
    pub fn parse(arg: &str) -> Result<Self, String> {
        let arg = arg.trim();
        match arg.to_ascii_lowercase().as_str() {
            "" => Err("give off, auto or a command to run".to_string()),
            "off" | "0" | "false" | "no" => Ok(Self::Off),
            "auto" | "on" | "1" | "true" | "yes" => Ok(Self::Auto),
            _ => Ok(Self::Command(arg.to_string())),
        }
    }

    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }

    /// How the setting reads back to the person.
    pub fn label(&self) -> String {
        match self {
            Self::Off => "off".to_string(),
            Self::Auto => "auto".to_string(),
            Self::Command(c) => format!("command: {c}"),
        }
    }

    /// The raw setting value as passed to `/verify` (round-trips through [`Self::parse`]).
    pub fn as_str(&self) -> &str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::Command(c) => c,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_and_a_command_parse() {
        assert_eq!(VerifyMode::parse("off"), Ok(VerifyMode::Off));
        assert_eq!(VerifyMode::parse(" Auto "), Ok(VerifyMode::Auto));
        assert_eq!(VerifyMode::parse("on"), Ok(VerifyMode::Auto));
        assert_eq!(VerifyMode::parse("make lint"), Ok(VerifyMode::Command("make lint".into())));
        assert!(VerifyMode::parse("  ").is_err());
        for m in [VerifyMode::Off, VerifyMode::Auto, VerifyMode::Command("cargo check".into())] {
            assert_eq!(VerifyMode::parse(m.as_str()), Ok(m));
        }
    }

    #[test]
    fn the_default_is_auto() {
        assert_eq!(VerifyMode::default(), VerifyMode::Auto);
        assert_eq!(VerifyMode::Command("x y".into()).label(), "command: x y");
    }
}
