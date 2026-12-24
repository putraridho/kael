//! Everything a backend needs to run one turn.

use std::path::PathBuf;

/// Everything a backend needs to run one turn.
#[derive(Debug, Clone)]
pub struct TurnRequest {
    pub dir: PathBuf,
    pub model: String,
    pub prompt: String,
    /// Images to send with the prompt (absolute paths); see [`kael_turn::application::attach`].
    pub images: Vec<PathBuf>,
    pub session_id: Option<String>,
    /// What the turn may do without asking; used by Claude Code, DeepSeek and Antigravity.
    pub mode: kael_approval::domain::mode::Mode,
    /// Whether the person trusted this project's own Claude Code settings (its hooks and
    /// permissions); only Claude Code reads them. Decided by the caller, see
    /// [`kael_approval::application::extension_hooks::trust::project_settings_trusted`].
    pub trust_project_settings: bool,
    /// Folders besides `dir` the turn may read and edit (`/add-dir`); the one list every
    /// backend reads, from the project's `additionalDirectories`.
    pub extra_dirs: Vec<PathBuf>,
}

/// The prompt with the attached images listed by path, for CLIs that take no image input
/// but open files themselves: Gemini CLI, and an ACP agent (Antigravity, Grok, DeepSeek
/// Harness) that does not advertise image prompts.
pub fn prompt_with_images(req: &TurnRequest) -> String {
    if req.images.is_empty() {
        return req.prompt.clone();
    }
    let paths: Vec<String> = req.images.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    format!("{}\n\nAttached images (open them from these paths): {}", req.prompt, paths.join(", "))
}
