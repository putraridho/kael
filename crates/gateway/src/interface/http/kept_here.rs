//! What stays on this computer: a request about a project whose settings turn local-only mode on, or
//! any at all when the person's own do, is answered here with the reason.

use std::path::Path;

use anyhow::Result;
use axum::body::Body;
use axum::http::{HeaderMap, Response, StatusCode};
use serde_json::{json, Value};

use crate::application::app_state::App;
use crate::infrastructure::request_signals::find_cwd;

use super::proxy_handler::header;

/// The folder `kael-claude` started the session in, in hex, on each of its requests.
pub(super) const FOLDER_HEADER: &str = "x-kael-folder";

/// Why this request may not leave: every folder it may be about is asked, the one it was started in,
/// the one its session named first, the one it last stayed here for and the one in its own words.
pub(super) async fn why(app: &App, headers: &HeaderMap, session: Option<&str>, body: Option<&Value>) -> Option<String> {
    let (first, kept) = match session {
        Some(id) => app.sessions.lock().await.get(id).map(|s| (s.tracking.turns.cwd(id), s.kept_folder.clone())).unwrap_or_default(),
        None => (None, None),
    };
    let mut folders: Vec<String> = [header(headers, FOLDER_HEADER).and_then(from_hex), first, kept, body.and_then(find_cwd)].into_iter().flatten().collect();
    folders.sort();
    folders.dedup();
    if folders.is_empty() {
        return (app.kept_here)(None);
    }
    let (why, folder) = folders.into_iter().find_map(|folder| Some(((app.kept_here)(Some(Path::new(&folder)))?, folder)))?;
    if let Some(id) = session {
        app.sessions.lock().await.entry(id, &app.turns_path).kept_folder = Some(folder);
    }
    Some(why)
}

/// The answer to a request that stays here. A 400 is what Claude Code shows as it is, without
/// trying again.
pub(super) fn refused(why: &str) -> Result<Response<Body>> {
    let body = json!({"type": "error", "error": {"type": "invalid_request_error", "message": format!("Kael sent nothing: {why}")}});
    Ok(Response::builder().status(StatusCode::BAD_REQUEST).header("content-type", "application/json").body(Body::from(body.to_string()))?)
}

fn from_hex(text: &str) -> Option<String> {
    let bytes: Option<Vec<u8>> = text.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect();
    String::from_utf8(bytes?).ok().filter(|folder| !folder.is_empty())
}
