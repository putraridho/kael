//! How hard a model is asked to think, in the terms a provider's CLI takes.
//!
//! Claude Code (and DeepSeek through it) takes a thinking budget from `MAX_THINKING_TOKENS`;
//! Codex takes `model_reasoning_effort`. Which level a turn gets is decided in
//! [`kael_turn::domain::effort`]; this file only says what a level means to a CLI.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub const ALL: [Effort; 3] = [Effort::Low, Effort::Medium, Effort::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// The thinking budget Claude Code is given, in tokens.
    pub fn thinking_tokens(self) -> u32 {
        match self {
            Self::Low => 4_000,
            Self::Medium => 10_000,
            Self::High => 31_999,
        }
    }

    /// The reasoning-effort level the DeepSeek Harness takes (`off`/`low`/`high`/`max`). Its
    /// three levels map onto `low`/`high`/`max` because `high` is dsh's "default balance for
    /// most tasks" (everyday) and `max` its "hardest quality-first" level.
    pub fn deepseek_name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "high",
            Self::High => "max",
        }
    }
}
