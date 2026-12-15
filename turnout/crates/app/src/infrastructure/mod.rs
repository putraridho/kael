//! Live `jev-chat-io` / `jev-usage-io` / `git` wiring, `--check-text` font raster check and RGBA PNG writer.

pub mod clipboard;

use std::fs::File;
use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use gpui::{font, point, px, PlatformTextSystem, RenderGlyphParams};
use jev_chat_core::ipc::{
    ChatAttachResult, ChatAttachment, ChatDecision, ChatEvent, ChatMessage, ChatMode, ChatPermissionReply, ChatPin,
    ChatRole, ChatSessionState,
};
use jev_chat_io::engine_bridge::{RewindPreview, RewindRefused, RewindReport};
use jev_chat_io::service::{ChatServiceHandle, RewindFailed};
use jev_chat_io::settings::MemoryChoices;
use jev_usage_io::localtime::SystemLocalTime;
use jev_usage_io::notifier::{DesktopNotifier, NotifyRustSink};
use tokio::sync::{broadcast, oneshot};
use turnout_conversation::application::ConversationSource;
use turnout_conversation::domain::VerifyMode;
use turnout_conversation::infrastructure::center_from_live_chat;
use turnout_conversation::CenterColumnModel;
use turnout_details::application::DetailsSource;
use turnout_details::domain::{ChangedFileEntry, DiffFile, DiffItem, DiffLineKind, FileStatus, ReviewChangesModel};
use turnout_details::infrastructure::{default_details, details_from_providers};
use turnout_details::DetailsSidebar;
use turnout_kit::infrastructure::fonts;
use turnout_kit::{Status, MONO, SANS, SERIF};
use turnout_sessions::application::SessionsSource;
use turnout_sessions::domain::SessionSummary;
use turnout_sessions::infrastructure::sidebar_from_live_history;
use turnout_sessions::SessionsSidebar;

use crate::application::LiveServices;

const FACES: [&str; 3] = [SANS, MONO, SERIF];

/// Verifies that `text` loads Turnout's bundled `DM Sans`, `DM Mono` and `Instrument Serif` faces
/// and rasterizes a non-empty `'A'` glyph in each.
pub fn check_bundled_faces(text: &dyn PlatformTextSystem) -> Result<(), String> {
    text.add_fonts(fonts::all())
        .map_err(|why| format!("bundled fonts failed to load: {why}"))?;
    for family in FACES {
        let id = text
            .font_id(&font(family))
            .map_err(|why| format!("{family} not found: {why}"))?;
        let glyph = text
            .glyph_for_char(id, 'A')
            .ok_or_else(|| format!("{family} has no glyph for 'A'"))?;
        let params = RenderGlyphParams {
            font_id: id,
            glyph_id: glyph,
            font_size: px(16.0),
            subpixel_variant: point(0, 0),
            scale_factor: 2.0,
            is_emoji: false,
            subpixel_rendering: false,
            dilation: 0,
        };
        let bounds = text
            .glyph_raster_bounds(&params)
            .map_err(|why| format!("{family} raster failed: {why}"))?;
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            return Err(format!("{family} drew zero pixels"));
        }
    }
    Ok(())
}

/// Runs [`check_bundled_faces`] on the host platform's headless text system and exits `0` or `1`.
pub fn run_text_check_and_exit() -> ! {
    let platform = gpui_platform::current_platform(!cfg!(target_os = "windows"));
    match check_bundled_faces(platform.text_system().as_ref()) {
        Ok(()) => {
            println!("turnout: text draws ({})", FACES.join(", "));
            std::process::exit(0);
        }
        Err(why) => {
            eprintln!("turnout: {why}");
            std::process::exit(1);
        }
    }
}

/// Downscales `rgba` (`width × height`) by integer `scale` (`>= 1`) and writes a logical-pixel RGBA PNG to `path`.
pub fn save_scaled_png(path: &Path, width: u32, height: u32, rgba: &[u8], scale: u32) -> Result<(), String> {
    let s = scale.max(1);
    let (w, h) = (width / s, height / s);
    if w == 0 || h == 0 {
        return Err("empty capture dimensions".to_owned());
    }
    let mut out = vec![0_u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0_u32; 4];
            for dy in 0..s {
                for dx in 0..s {
                    let idx = (((y * s + dy) * width + (x * s + dx)) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += u32::from(rgba[idx + c]);
                    }
                }
            }
            let dst = ((y * w + x) * 4) as usize;
            let denom = s * s;
            for c in 0..4 {
                out[dst + c] = ((sum[c] + denom / 2) / denom) as u8;
            }
        }
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let file = File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&out))
        .map_err(|e| e.to_string())
}

struct LiveSessionReader {
    folder_display: String,
}

impl SessionsSource for LiveSessionReader {
    fn load_sidebar(&self) -> SessionsSidebar {
        let page = jev_chat_io::engine_bridge::history_page(None, None, None, 12);
        sidebar_from_live_history(&self.folder_display, &[], &page.entries)
    }
}

struct LiveConversationReader {
    folder_name: String,
}

impl ConversationSource for LiveConversationReader {
    fn load_center(&self) -> CenterColumnModel {
        let page = jev_chat_io::engine_bridge::history_page(None, None, None, 1);
        let title = page
            .entries
            .first()
            .map(|e| e.title.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(&self.folder_name);
        center_from_live_chat(title, &[], ChatMode::Ask, false, "", None, &[])
    }
}

struct LiveDetailsReader;

impl DetailsSource for LiveDetailsReader {
    fn load_details(&self) -> DetailsSidebar {
        default_details()
    }
}

/// Shortens `path` with `~` when rooted under `home`.
pub fn shorten_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(h) = home {
        if let Ok(rel) = path.strip_prefix(h) {
            let tail = rel.to_string_lossy();
            return if tail.is_empty() { "~".to_owned() } else { format!("~/{tail}") };
        }
    }
    path.to_string_lossy().into_owned()
}

/// Builds static read-only live services rooted at the current git repository or working directory.
pub fn build_live_services() -> LiveServices {
    let cwd = std::env::current_dir().ok();
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let workspace = jev_chat_io::service::default_workspace(cwd, home.clone());
    let folder_display = shorten_home(&workspace, home.as_deref());
    let folder_name = workspace
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Turnout".to_owned());
    let _ = jev_usage_io::wiring::app_dir();
    LiveServices {
        sessions: Box::new(LiveSessionReader { folder_display }),
        conversation: Box::new(LiveConversationReader { folder_name }),
        details: Box::new(LiveDetailsReader),
    }
}

/// Summary of uncommitted git changes in the active workspace.
#[derive(Clone, Debug)]
pub struct WorkspaceDiff {
    /// Number of changed files.
    pub file_count: u32,
    /// Total added lines.
    pub added: u32,
    /// Total deleted lines.
    pub deleted: u32,
    /// Full `ReviewChangesModel` for the `Changes` view.
    pub review: ReviewChangesModel,
}

/// Interactive runtime handle driving live `jev-chat-io`, `jev-usage-io` and git diff queries.
#[derive(Clone)]
pub struct LiveHandle {
    rt: Arc<tokio::runtime::Runtime>,
    chat: ChatServiceHandle,
    usage: Option<jev_usage_io::service::ServiceHandle>,
    _watch: Arc<Option<jev_usage_io::watch::WatchGuard>>,
    home: Option<PathBuf>,
}

impl LiveHandle {
    /// Starts the Tokio runtime, usage poller and `ChatServiceHandle` rooted at the current workspace.
    pub fn start() -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("failed to start tokio runtime: {e}"))?;
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
        let workspace = jev_chat_io::service::default_workspace(std::env::current_dir().ok(), home.clone());

        let (usage, signal, watch) = Self::start_usage(rt.handle());
        let chat = ChatServiceHandle::start(
            workspace,
            Arc::new(MemoryChoices::default()),
            signal,
            rt.handle().clone(),
        );
        Ok(Self {
            rt: Arc::new(rt),
            chat,
            usage,
            _watch: Arc::new(watch),
            home,
        })
    }

    fn start_usage(
        handle: &tokio::runtime::Handle,
    ) -> (
        Option<jev_usage_io::service::ServiceHandle>,
        Option<tokio::sync::mpsc::Sender<jev_usage_core::port::SourceId>>,
        Option<jev_usage_io::watch::WatchGuard>,
    ) {
        let Some(base) = jev_usage_io::wiring::app_dir() else {
            return (None, None, None);
        };
        let dir = base.join("turnout");
        if std::fs::create_dir_all(&dir).is_err() {
            return (None, None, None);
        }
        let clock: Arc<dyn jev_usage_core::time::Clock> = Arc::new(jev_usage_io::clock::SystemClock);
        let notifier = Arc::new(DesktopNotifier::new(
            Arc::new(SystemLocalTime),
            clock,
            Arc::new(NotifyRustSink),
        ));
        let Some(started) = jev_usage_io::wiring::start(&dir, notifier, handle) else {
            return (None, None, None);
        };
        (Some(started.handle), Some(started.signal), started.watch)
    }

    /// Latest `ChatSessionState` snapshot.
    pub fn chat_state(&self) -> ChatSessionState {
        self.chat.state()
    }

    /// Subscribes to live `ChatEvent` updates from `ChatServiceHandle`.
    pub fn subscribe_chat(&self) -> broadcast::Receiver<ChatEvent> {
        self.chat.subscribe()
    }

    /// Subscribes to live `jev_usage_core::ipc::Snapshot` updates when the usage service is running.
    pub fn subscribe_usage(&self) -> Option<tokio::sync::watch::Receiver<jev_usage_core::ipc::Snapshot>> {
        self.usage.as_ref().map(jev_usage_io::service::ServiceHandle::subscribe)
    }

    /// Reads the left `SessionsSidebar` from `ChatServiceHandle`'s current state and saved history.
    pub fn load_sidebar(&self, state: &ChatSessionState) -> SessionsSidebar {
        let current = state.session_path.as_deref().map(PathBuf::from);
        let page = jev_chat_io::engine_bridge::history_page(current.as_deref(), None, None, 16);
        let folder_display = shorten_home(Path::new(&state.workspace), self.home.as_deref());
        let mut sidebar = sidebar_from_live_history(&folder_display, &state.background, &page.entries);
        if state.session_path.is_none() {
            let title = state
                .title
                .clone()
                .or_else(|| {
                    state
                        .messages
                        .first()
                        .map(|m| m.content.lines().next().unwrap_or_default().trim().to_owned())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_else(|| "New session".to_owned());
            let status = if state.pending_permission.is_some() {
                Status::Needs
            } else if state.busy {
                Status::Working
            } else {
                Status::Idle
            };
            let note = if state.pending_permission.is_some() {
                "Waiting on you".to_owned()
            } else if state.busy {
                state
                    .streaming_tools
                    .last()
                    .map_or_else(|| "Working…".to_owned(), |t| t.summary.clone())
            } else {
                "Draft".to_owned()
            };
            if let Some(first_group) = sidebar.groups.first_mut() {
                for r in &mut first_group.rows {
                    r.selected = false;
                }
                first_group.rows.insert(
                    0,
                    SessionSummary {
                        id: "__front__".into(),
                        title,
                        time: "now".into(),
                        note,
                        status,
                        selected: true,
                        in_folder: true,
                    },
                );
            }
        }
        sidebar
    }

    /// Reads the right `DetailsSidebar` from the live usage service (or defaults) and current file count.
    pub fn load_details(&self, usage_open: bool, changed_files: u32) -> DetailsSidebar {
        let mut details = if let Some(u) = &self.usage {
            let snap = u.snapshot();
            let mapped = details_from_providers(&snap.providers);
            if mapped.usage.is_empty() {
                default_details()
            } else {
                mapped
            }
        } else {
            default_details()
        };
        details.usage_open = usage_open;
        details.files_meta = Some(format!("{changed_files} changed"));
        details
    }

    /// Validates file paths for staging in the composer.
    pub fn check_attachments(&self, paths: &[PathBuf]) -> Vec<ChatAttachment> {
        let raw: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        self.chat
            .attach_paths(raw)
            .into_iter()
            .filter_map(|r| match r {
                ChatAttachResult::Ready { attachment } => Some(attachment),
                ChatAttachResult::Refused { .. } => None,
            })
            .collect()
    }

    /// Stages pasted or clipboard image bytes on disk and returns the resulting attachment.
    pub fn stage_bytes(&self, name: &str, bytes: &[u8]) -> Option<ChatAttachment> {
        match self.chat.attach_bytes(name, bytes).ok()? {
            ChatAttachResult::Ready { attachment } => Some(attachment),
            ChatAttachResult::Refused { .. } => None,
        }
    }

    /// Stages long pasted text on disk as a `"Pasted text"` attachment.
    pub fn stage_text(&self, text: &str) -> Option<ChatAttachment> {
        match self.chat.attach_text(text).ok()? {
            ChatAttachResult::Ready { attachment } => Some(attachment),
            ChatAttachResult::Refused { .. } => None,
        }
    }

    /// Sends or queues `prompt` with `attachment_paths`.
    pub fn send_prompt(&self, prompt: String, attachment_paths: Vec<String>) {
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.send_prompt(prompt, attachment_paths).await;
        });
    }

    /// Cancels the running turn in the front session.
    pub fn cancel_turn(&self) {
        let _ = self.chat.cancel_turn();
    }

    /// Removes a queued prompt by id; returns `true` when it was still queued and removed.
    pub fn unqueue(&self, id: u64) -> bool {
        self.chat.unqueue(id).is_ok()
    }

    /// Answers a pending tool permission prompt.
    pub fn answer_permission(&self, request_id: String, decision: ChatDecision) {
        let _ = self
            .chat
            .answer_permission(ChatPermissionReply { request_id, decision });
    }

    /// Sets the active `ChatMode` (`Ask`, `Edit`, `Plan`, `Auto`).
    pub fn set_mode(&self, mode: ChatMode) {
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.set_mode(mode).await;
        });
    }

    /// Updates the model routing pin.
    pub fn set_pin(&self, pin: ChatPin) {
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.set_pin(pin).await;
        });
    }

    /// Toggles `/orchestrate` worker delegation.
    pub fn set_orchestrate(&self, on: bool) {
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.set_orchestrate(on).await;
        });
    }

    /// Names the session (`/rename`), saved with it so every list shows the name and nothing
    /// automatic replaces it; an empty `name` hands naming back to the model.
    pub fn rename_session(&self, name: String) {
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.rename_session(name).await;
        });
    }

    /// Starts a fresh conversation in the current workspace.
    pub fn new_session(&self) {
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.new_session().await;
        });
    }

    /// Opens a saved session path or switches to a background chat (`bg-<id>`).
    pub fn open_session(&self, id: String) {
        if id == "__front__" {
            return;
        }
        if let Some(bg_raw) = id.strip_prefix("bg-") {
            if let Ok(chat_id) = bg_raw.parse::<u32>() {
                let _ = self.chat.show(chat_id);
            }
            return;
        }
        let chat = self.chat.clone();
        self.rt.spawn(async move {
            let _ = chat.open_session(id).await;
        });
    }

    /// Switches the active workspace directory.
    pub fn set_workspace(&self, dir: PathBuf) {
        let chat = self.chat.clone();
        let raw = dir.to_string_lossy().into_owned();
        self.rt.spawn(async move {
            let _ = chat.set_workspace(raw).await;
        });
    }

    /// Previews rewinding the active chat to just before `message_id`.
    pub fn rewind_preview(&self, message_id: u64) -> Option<Result<RewindPreview, RewindRefused>> {
        self.chat.rewind_preview(message_id)
    }

    /// Rewinds the active chat and its workspace files to the checkpoint before `message_id`.
    pub fn rewind(&self, message_id: u64) -> oneshot::Receiver<Result<RewindReport, RewindFailed>> {
        let chat = self.chat.clone();
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let _ = tx.send(chat.rewind(message_id).await);
        });
        rx
    }

    /// Computes uncommitted git diff statistics and unified hunks for `workspace`.
    pub fn read_workspace_diff(&self, workspace: &str) -> WorkspaceDiff {
        read_git_diff(Path::new(workspace))
    }

    /// Returns an empty `WorkspaceDiff` placeholder while an async diff refresh runs.
    pub fn empty_workspace_diff(&self, workspace: &str) -> WorkspaceDiff {
        empty_workspace_diff(Path::new(workspace))
    }
}

/// Resolves the initiating `ChatRole::User` message ID for the `turn_idx`-th assistant turn.
pub fn user_message_id_for_turn(messages: &[ChatMessage], turn_idx: usize) -> Option<u64> {
    let mut last_user: Option<u64> = None;
    let mut seen_turns = 0_usize;
    for msg in messages {
        match msg.role {
            ChatRole::User => last_user = Some(msg.id),
            ChatRole::Assistant => {
                if seen_turns == turn_idx {
                    return last_user;
                }
                seen_turns += 1;
            }
            ChatRole::System => {}
        }
    }
    None
}

/// Reads uncommitted changes in `workspace` via `git diff HEAD` and maps them to `WorkspaceDiff`.
pub fn read_git_diff(workspace: &Path) -> WorkspaceDiff {
    let output = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(["diff", "--no-color", "-U3", "HEAD"])
        .output();
    let Ok(out) = output else {
        return empty_workspace_diff(workspace);
    };
    if !out.status.success() {
        return empty_workspace_diff(workspace);
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    parse_unified_git_diff(workspace, &raw)
}

fn empty_workspace_diff(workspace: &Path) -> WorkspaceDiff {
    WorkspaceDiff {
        file_count: 0,
        added: 0,
        deleted: 0,
        review: ReviewChangesModel {
            title: "Changes".into(),
            sub: format!("Working tree clean in {}", workspace.display()),
            view_mode: "Unified".into(),
            commit_label: "Clean".into(),
            files: Vec::new(),
            side_files: Vec::new(),
            side_meta: "0".into(),
            side_note: "No uncommitted changes in this repository.".into(),
            test_summary: None,
        },
    }
}

fn parse_unified_git_diff(workspace: &Path, raw: &str) -> WorkspaceDiff {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut side_files: Vec<ChangedFileEntry> = Vec::new();
    let mut total_add = 0_u32;
    let mut total_del = 0_u32;

    let mut cur_path: Option<String> = None;
    let mut cur_new = false;
    let mut cur_del_file = false;
    let mut cur_add = 0_u32;
    let mut cur_del = 0_u32;
    let mut cur_items: Vec<DiffItem> = Vec::new();
    let mut old_ln = 0_u32;
    let mut new_ln = 0_u32;

    let flush = |path: Option<String>,
                 is_new: bool,
                 is_del: bool,
                 add: u32,
                 del: u32,
                 items: Vec<DiffItem>,
                 files: &mut Vec<DiffFile>,
                 side: &mut Vec<ChangedFileEntry>| {
        let Some(p) = path else {
            return;
        };
        let (dir, name) = match p.rsplit_once('/') {
            Some((d, n)) => (format!("{d}/"), n.to_owned()),
            None => (String::new(), p.clone()),
        };
        let status = if is_new {
            FileStatus::Added
        } else if is_del {
            FileStatus::Deleted
        } else {
            FileStatus::Modified
        };
        let selected = side.is_empty();
        side.push(ChangedFileEntry {
            name,
            dir,
            status,
            add,
            del,
            selected,
        });
        files.push(DiffFile {
            path: p,
            add,
            del,
            is_new,
            open: true,
            items,
        });
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(
                cur_path.take(),
                cur_new,
                cur_del_file,
                cur_add,
                cur_del,
                std::mem::take(&mut cur_items),
                &mut files,
                &mut side_files,
            );
            cur_new = false;
            cur_del_file = false;
            cur_add = 0;
            cur_del = 0;
            let picked = rest
                .rsplit_once(" b/")
                .map(|(_, b)| b.trim_matches('"'))
                .unwrap_or_else(|| {
                    rest.split_whitespace()
                        .nth(1)
                        .unwrap_or_default()
                        .trim_start_matches("b/")
                })
                .to_owned();
            cur_path = (!picked.is_empty()).then_some(picked);
            continue;
        }
        if line.starts_with("new file mode") {
            cur_new = true;
            continue;
        }
        if line.starts_with("deleted file mode") {
            cur_del_file = true;
            continue;
        }
        if line.starts_with("index ") || line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
        if line.starts_with("@@") {
            let (o_start, n_start) = parse_hunk_numbers(line);
            old_ln = o_start;
            new_ln = n_start;
            cur_items.push(DiffItem::Hunk(line.to_owned()));
            continue;
        }
        if cur_path.is_none() {
            continue;
        }
        if cur_items.len() >= 120 {
            if !matches!(cur_items.last(), Some(DiffItem::More(_))) {
                cur_items.push(DiffItem::More("More lines in git diff…".into()));
            }
            if line.starts_with('+') {
                cur_add += 1;
                total_add += 1;
            } else if line.starts_with('-') {
                cur_del += 1;
                total_del += 1;
            }
            continue;
        }
        if let Some(added) = line.strip_prefix('+') {
            cur_add += 1;
            total_add += 1;
            cur_items.push(DiffItem::Line {
                kind: DiffLineKind::Add,
                old_no: String::new(),
                new_no: new_ln.to_string(),
                text: added.to_owned(),
                marked: false,
            });
            new_ln += 1;
        } else if let Some(removed) = line.strip_prefix('-') {
            cur_del += 1;
            total_del += 1;
            cur_items.push(DiffItem::Line {
                kind: DiffLineKind::Del,
                old_no: old_ln.to_string(),
                new_no: String::new(),
                text: removed.to_owned(),
                marked: false,
            });
            old_ln += 1;
        } else if let Some(ctx) = line.strip_prefix(' ') {
            cur_items.push(DiffItem::Line {
                kind: DiffLineKind::Context,
                old_no: old_ln.to_string(),
                new_no: new_ln.to_string(),
                text: ctx.to_owned(),
                marked: false,
            });
            old_ln += 1;
            new_ln += 1;
        }
    }
    flush(
        cur_path.take(),
        cur_new,
        cur_del_file,
        cur_add,
        cur_del,
        cur_items,
        &mut files,
        &mut side_files,
    );

    let untracked = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(["ls-files", "--others", "--exclude-standard"])
        .output();
    if let Ok(uout) = untracked {
        if uout.status.success() {
            let listing = String::from_utf8_lossy(&uout.stdout);
            for rel in listing.lines().map(str::trim).filter(|s| !s.is_empty()).take(40) {
                if files.iter().any(|f| f.path == rel) {
                    continue;
                }
                let full = workspace.join(rel);
                let Some((items, add_count)) = read_untracked_preview(&full) else {
                    continue;
                };
                total_add += add_count;
                flush(
                    Some(rel.to_owned()),
                    true,
                    false,
                    add_count,
                    0,
                    items,
                    &mut files,
                    &mut side_files,
                );
            }
        }
    }

    if files.is_empty() {
        return empty_workspace_diff(workspace);
    }
    let count = u32::try_from(files.len()).unwrap_or(0);
    let noun = if count == 1 { "1 file" } else { &format!("{count} files") };
    WorkspaceDiff {
        file_count: count,
        added: total_add,
        deleted: total_del,
        review: ReviewChangesModel {
            title: "Changes".into(),
            sub: format!("Uncommitted changes in {}", workspace.display()),
            view_mode: "Unified".into(),
            commit_label: format!("Commit {noun}"),
            files,
            side_files,
            side_meta: count.to_string(),
            side_note: "Live diff from git HEAD in the active workspace.".into(),
            test_summary: None,
        },
    }
}

fn parse_hunk_numbers(header: &str) -> (u32, u32) {
    let mut old_start = 1_u32;
    let mut new_start = 1_u32;
    for tok in header.split_whitespace() {
        if let Some(o) = tok.strip_prefix('-') {
            let num = o.split(',').next().unwrap_or("1");
            if let Ok(v) = num.parse::<u32>() {
                old_start = v;
            }
        } else if let Some(n) = tok.strip_prefix('+') {
            let num = n.split(',').next().unwrap_or("1");
            if let Ok(v) = num.parse::<u32>() {
                new_start = v;
            }
        }
    }
    (old_start, new_start)
}

/// Persisted UI preferences stored in `~/.local/state/jev-router/turnout-prefs.conf`.
#[derive(Clone, Debug)]
pub struct TurnoutPrefs {
    /// Theme mode (`dark`, `light`, `system`).
    pub theme: turnout_kit::ThemeMode,
    /// Conversation & composer text size.
    pub text_size: turnout_kit::TextSize,
    /// Spacing density.
    pub spacing: turnout_kit::Spacing,
    /// Selected effort level (`Default`, `Auto`, `Low`, `Medium`, `High`).
    pub effort: &'static str,
    /// Codex long-running toggle.
    pub work_for_hours: bool,
    /// Whether assistant reasoning/thinking blocks are shown.
    pub show_reasoning: bool,
    /// Post-turn automatic verification policy (`Auto`, `Always`, `Off`).
    pub verify_mode: VerifyMode,
    /// Saved width of the left `Sessions` rail.
    pub left_width: f32,
    /// Saved width of the right `Details` / `Files` rail.
    pub right_width: f32,
}

impl Default for TurnoutPrefs {
    fn default() -> Self {
        Self {
            theme: turnout_kit::ThemeMode::Dark,
            text_size: turnout_kit::TextSize::Default,
            spacing: turnout_kit::Spacing::Comfortable,
            effort: "High",
            work_for_hours: false,
            show_reasoning: false,
            verify_mode: VerifyMode::Auto,
            left_width: 256.0,
            right_width: 296.0,
        }
    }
}

fn prefs_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_STATE_HOME") {
        if !xdg.trim().is_empty() {
            return Some(PathBuf::from(xdg).join("jev-router").join("turnout-prefs.conf"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".local").join("state").join("jev-router").join("turnout-prefs.conf"))
}

/// Loads persisted Turnout UI preferences, falling back to defaults if missing or invalid.
pub fn load_prefs() -> TurnoutPrefs {
    let mut prefs = TurnoutPrefs::default();
    let Some(path) = prefs_path() else {
        return prefs;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return prefs;
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "theme" => {
                if let Some(m) = turnout_kit::ThemeMode::parse(v.trim()) {
                    prefs.theme = m;
                }
            }
            "text_size" => {
                prefs.text_size = match v.trim() {
                    "Small" => turnout_kit::TextSize::Small,
                    "Large" => turnout_kit::TextSize::Large,
                    "Larger" | "XL" => turnout_kit::TextSize::Larger,
                    _ => turnout_kit::TextSize::Default,
                };
            }
            "spacing" => {
                prefs.spacing = match v.trim() {
                    "Compact" => turnout_kit::Spacing::Compact,
                    _ => turnout_kit::Spacing::Comfortable,
                };
            }
            "effort" => {
                prefs.effort = match v.trim() {
                    "Default" => "Default",
                    "Auto" => "Auto",
                    "Low" => "Low",
                    "Medium" => "Medium",
                    _ => "High",
                };
            }
            "work_for_hours" => prefs.work_for_hours = v.trim() == "true",
            "show_reasoning" => prefs.show_reasoning = v.trim() == "true",
            "verify_mode" => prefs.verify_mode = VerifyMode::parse(v.trim()),
            "left_width" => {
                if let Ok(w) = v.trim().parse::<f32>() {
                    prefs.left_width = w.clamp(180.0, 440.0);
                }
            }
            "right_width" => {
                if let Ok(w) = v.trim().parse::<f32>() {
                    prefs.right_width = w.clamp(220.0, 520.0);
                }
            }
            _ => {}
        }
    }
    prefs
}

/// Saves Turnout UI preferences atomically.
pub fn save_prefs(prefs: &TurnoutPrefs) {
    let Some(path) = prefs_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let theme_str = match prefs.theme {
        turnout_kit::ThemeMode::Light => "light",
        turnout_kit::ThemeMode::Dark => "dark",
        turnout_kit::ThemeMode::System => "system",
    };
    let spacing_str = match prefs.spacing {
        turnout_kit::Spacing::Compact => "Compact",
        turnout_kit::Spacing::Comfortable => "Comfortable",
    };
    let body = format!(
        "theme={theme_str}\ntext_size={}\nspacing={spacing_str}\neffort={}\nwork_for_hours={}\nshow_reasoning={}\nverify_mode={}\nleft_width={:.1}\nright_width={:.1}\n",
        prefs.text_size.name(),
        prefs.effort,
        prefs.work_for_hours,
        prefs.show_reasoning,
        prefs.verify_mode.as_str(),
        prefs.left_width,
        prefs.right_width,
    );
    let tmp = path.with_extension(format!("conf.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Opens `workspace` in the user's system terminal application.
pub fn open_in_terminal(workspace: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").args(["-a", "Terminal", workspace]).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd")
            .args(["/C", "start", "", "/D", workspace, "cmd"])
            .spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let term = std::env::var("TERMINAL").unwrap_or_else(|_| "x-terminal-emulator".into());
        let _ = Command::new(term).current_dir(workspace).spawn();
    }
}

/// Maximum byte size read for an untracked file preview in Changes.
const MAX_UNTRACKED_DIFF_BYTES: u64 = 512 * 1024;

fn read_untracked_preview(full: &Path) -> Option<(Vec<DiffItem>, u32)> {
    let meta = std::fs::metadata(full).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_UNTRACKED_DIFF_BYTES {
        let kb = meta.len().div_ceil(1024);
        return Some((vec![DiffItem::More(format!("New file too large to preview ({kb} KB)"))], 0));
    }
    let file = File::open(full).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_UNTRACKED_DIFF_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_UNTRACKED_DIFF_BYTES {
        let kb = (bytes.len() as u64).div_ceil(1024);
        return Some((vec![DiffItem::More(format!("New file too large to preview ({kb} KB)"))], 0));
    }
    let is_binary = bytes.iter().take(1024).any(|&b| b == 0);
    let mut items = Vec::new();
    let mut add_count = 0_u32;
    if is_binary {
        items.push(DiffItem::More("New binary file".into()));
    } else {
        let text = String::from_utf8_lossy(&bytes);
        for (i, ln) in text.lines().enumerate() {
            add_count += 1;
            if i < 120 {
                items.push(DiffItem::Line {
                    kind: DiffLineKind::Add,
                    old_no: String::new(),
                    new_no: (i + 1).to_string(),
                    text: ln.to_owned(),
                    marked: false,
                });
            } else if i == 120 {
                items.push(DiffItem::More("More lines in new file…".into()));
            }
        }
    }
    Some((items, add_count))
}

/// Writes exported session Markdown to `path`.
pub fn write_markdown_file(path: &Path, markdown: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, markdown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jev_chat_core::ipc::ChatTurnStatus;

    fn msg(id: u64, role: ChatRole) -> ChatMessage {
        ChatMessage {
            id,
            role,
            content: String::new(),
            thinking: None,
            provider: None,
            model: None,
            route_reason: None,
            usage: None,
            took_ms: None,
            at_ms: None,
            status: ChatTurnStatus::Answered,
            tool_calls: Vec::new(),
            changed_files: Vec::new(),
            attachments: Vec::new(),
        }
    }

    #[test]
    fn user_message_id_for_turn_maps_assistant_turn_to_preceding_user_prompt() {
        let msgs = vec![
            msg(10, ChatRole::User),
            msg(11, ChatRole::Assistant),
            msg(12, ChatRole::System),
            msg(20, ChatRole::User),
            msg(21, ChatRole::Assistant),
        ];
        assert_eq!(user_message_id_for_turn(&msgs, 0), Some(10));
        assert_eq!(user_message_id_for_turn(&msgs, 1), Some(20));
        assert_eq!(user_message_id_for_turn(&msgs, 2), None);
    }

    #[test]
    fn untracked_preview_caps_large_files_without_reading_them() {
        let dir = std::env::temp_dir().join(format!("turnout-diff-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let big = dir.join("huge.log");
        let file = File::create(&big).expect("create big file");
        file.set_len(MAX_UNTRACKED_DIFF_BYTES + 4096).expect("set len");

        let (items, add_count) = read_untracked_preview(&big).expect("preview");
        assert_eq!(add_count, 0);
        assert!(matches!(
            items.as_slice(),
            [DiffItem::More(msg)] if msg.contains("too large to preview")
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
