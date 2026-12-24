//! Read the desktop clipboard explicitly: terminals only paste text themselves.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

const MAX_BYTES: u64 = 20 * 1024 * 1024;

async fn read(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?.take(MAX_BYTES + 1);
    let result = tokio::time::timeout(Duration::from_secs(2), async {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).await.ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        child.wait().await.ok()?.success().then_some(bytes)
    })
    .await
    .ok()
    .flatten();
    if result.is_none() {
        let _ = child.kill().await;
    }
    result
}

/// Ctrl-V reads an image (PNG, JPEG, WebP, GIF, or macOS TIFF), file-manager selection,
/// or text on macOS, Wayland, and X11.
/// Saved images stay available to resumed turns, with owner-only permissions.
pub async fn paste_from_clipboard(state: Option<&Path>) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        return paste_from_macos_clipboard(state).await;
    }
    #[cfg(not(target_os = "macos"))]
    {
        paste_from_linux_clipboard(state).await
    }
}

#[cfg(not(target_os = "macos"))]
async fn paste_from_linux_clipboard(state: Option<&Path>) -> Result<String, String> {
    let has = |key| std::env::var_os(key).is_some_and(|value| !value.is_empty());
    let mut sources = Vec::new();
    if has("WAYLAND_DISPLAY") {
        sources.push((
            "wl-paste",
            vec!["--list-types"],
            vec!["--no-newline", "--type"],
        ));
    }
    if has("DISPLAY") {
        sources.push((
            "xclip",
            vec!["-selection", "clipboard", "-o", "-t", "TARGETS"],
            vec!["-selection", "clipboard", "-o", "-t"],
        ));
    }
    for (program, list_args, args) in sources {
        let Some(types) = read(program, &list_args).await else {
            continue;
        };
        let types = String::from_utf8_lossy(&types);
        for mime in [
            "image/png",
            "image/jpeg",
            "image/webp",
            "image/gif",
            "text/uri-list",
            "text/plain;charset=utf-8",
            "UTF8_STRING",
            "text/plain",
        ] {
            if !types.lines().any(|line| line.trim() == mime) {
                continue;
            }
            let mut args = args.clone();
            args.push(mime);
            let Some(bytes) = read(program, &args).await else {
                continue;
            };
            if let Some(kind) = ImageKind::from_mime(mime) {
                return save_image(&bytes, kind, state);
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let text = if mime == "text/uri-list" {
                format!(" {} ", uri_paths(&text))
            } else {
                text
            };
            let pasted = crate::tty::terminal_environment::sanitize_paste(&text);
            return Ok(pasted.text);
        }
    }
    Err("Cannot read the clipboard; on Linux install wl-clipboard (Wayland) or xclip (X11). You can also drag a file into the prompt.".into())
}

#[cfg(target_os = "macos")]
async fn paste_from_macos_clipboard(state: Option<&Path>) -> Result<String, String> {
    let info = read("osascript", &["-e", "clipboard info"])
        .await
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if info.contains("«class PNGf»") || info.contains("PNGf") {
        if let Some(bytes) = read_macos_image("«class PNGf»", "png", state).await {
            return save_image(&bytes, ImageKind::Png, state);
        }
    } else if info.contains("JPEG picture") || info.contains("«class JPEG»") {
        if let Some(bytes) = read_macos_image("JPEG picture", "jpg", state).await {
            return save_image(&bytes, ImageKind::Jpeg, state);
        }
    } else if info.contains("TIFF picture") || info.contains("«class TIFF»") {
        if let Some(bytes) = read_macos_tiff_as_png(state).await {
            return save_image(&bytes, ImageKind::Png, state);
        }
    } else if info.contains("«class furl»") {
        if let Some(bytes) = read("osascript", &["-e", "POSIX path of (the clipboard as «class furl»)"]).await {
            let raw = String::from_utf8_lossy(&bytes).trim().to_owned();
            if !raw.is_empty() {
                let path = Path::new(&raw);
                let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
                return Ok(format!(" {} ", encode_file_uri(&canonical)));
            }
        }
    }
    if let Some(bytes) = read("pbpaste", &[]).await {
        if let Ok(text) = String::from_utf8(bytes) {
            let pasted = crate::tty::terminal_environment::sanitize_paste(&text);
            return Ok(pasted.text);
        }
    }
    Err("Cannot read the clipboard. You can also drag a file into the prompt.".into())
}

#[cfg(target_os = "macos")]
async fn read_macos_image(class_expr: &str, ext: &str, state: Option<&Path>) -> Option<Vec<u8>> {
    let dir = clipboard_dir(state);
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let tmp = dir.join(format!("clip-{}-{stamp}.{ext}", std::process::id()));
    let script = format!(
        "on run argv\nset p to POSIX file (item 1 of argv)\nset f to open for access p with write permission\nset eof f to 0\nwrite (the clipboard as {class_expr}) to f\nclose access f\nend run"
    );
    let tmp_str = tmp.to_string_lossy().into_owned();
    let ok = read("osascript", &["-e", &script, "--", &tmp_str]).await.is_some();
    let bytes = if ok { std::fs::read(&tmp).ok() } else { None };
    let _ = std::fs::remove_file(&tmp);
    bytes
}

#[cfg(target_os = "macos")]
async fn read_macos_tiff_as_png(state: Option<&Path>) -> Option<Vec<u8>> {
    let tiff = read_macos_image("TIFF picture", "tiff", state).await?;
    let dir = clipboard_dir(state);
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let src = dir.join(format!("clip-src-{}-{stamp}.tiff", std::process::id()));
    let dst = dir.join(format!("clip-dst-{}-{stamp}.png", std::process::id()));
    std::fs::write(&src, &tiff).ok()?;
    let src_s = src.to_string_lossy().into_owned();
    let dst_s = dst.to_string_lossy().into_owned();
    let ok = read("sips", &["-s", "format", "png", &src_s, "--out", &dst_s]).await.is_some();
    let bytes = if ok { std::fs::read(&dst).ok() } else { None };
    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&dst);
    bytes
}

#[cfg(any(not(target_os = "macos"), test))]
fn uri_paths(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
enum ImageKind {
    Png,
    Jpeg,
    Webp,
    Gif,
}

impl ImageKind {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn from_mime(mime: &str) -> Option<Self> {
        match mime {
            "image/png" => Some(Self::Png),
            "image/jpeg" => Some(Self::Jpeg),
            "image/webp" => Some(Self::Webp),
            "image/gif" => Some(Self::Gif),
            _ => None,
        }
    }

    fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }

    fn matches_magic(self, bytes: &[u8]) -> bool {
        match self {
            Self::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            Self::Jpeg => bytes.starts_with(&[0xff, 0xd8, 0xff]),
            Self::Webp => bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
            Self::Gif => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        }
    }
}

fn clipboard_dir(state: Option<&Path>) -> std::path::PathBuf {
    state
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
        .join("clipboard")
}

fn encode_file_uri(path: &Path) -> String {
    let encoded = path
        .to_string_lossy()
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect::<String>();
    format!("file://{encoded}")
}

fn save_image(bytes: &[u8], kind: ImageKind, state: Option<&Path>) -> Result<String, String> {
    use std::io::Write;
    if !kind.matches_magic(bytes) {
        return Err(format!("The clipboard did not contain a valid {} image.", kind.ext().to_ascii_uppercase()));
    }
    let dir = clipboard_dir(state);
    let save = || -> std::io::Result<String> {
        std::fs::create_dir_all(&dir)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = dir.join(format!("paste-{}-{stamp}.{}", std::process::id(), kind.ext()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        file.write_all(bytes)?;
        let path = path.canonicalize()?;
        Ok(format!(" {} ", encode_file_uri(&path)))
    };
    save().map_err(|error| format!("Cannot save the clipboard image: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_image_becomes_an_attachment_and_is_private() {
        let dir = std::env::temp_dir().join(format!("jev-clipboard-test-{}", std::process::id()));
        let png = b"\x89PNG\r\n\x1a\nfixture";
        let text = save_image(png, ImageKind::Png, Some(&dir)).unwrap();
        let attached = kael_turn::application::attach::extract(&text, &dir);
        assert_eq!(attached.images.len(), 1);
        assert_eq!(std::fs::read(&attached.images[0]).unwrap(), png);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&attached.images[0])
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let jpg = b"\xff\xd8\xff\xe0jpegfixture";
        let jpg_text = save_image(jpg, ImageKind::Jpeg, Some(&dir)).unwrap();
        let jpg_attached = kael_turn::application::attach::extract(&jpg_text, &dir);
        assert_eq!(jpg_attached.images.len(), 1);
        assert_eq!(std::fs::read(&jpg_attached.images[0]).unwrap(), jpg);

        let webp = b"RIFF\x10\x00\x00\x00WEBPVP8 ";
        let webp_text = save_image(webp, ImageKind::Webp, Some(&dir)).unwrap();
        assert_eq!(kael_turn::application::attach::extract(&webp_text, &dir).images.len(), 1);

        let gif = b"GIF89afixture";
        let gif_text = save_image(gif, ImageKind::Gif, Some(&dir)).unwrap();
        assert_eq!(kael_turn::application::attach::extract(&gif_text, &dir).images.len(), 1);

        assert!(save_image(b"not png", ImageKind::Png, Some(&dir)).is_err());
        assert!(save_image(b"not jpg", ImageKind::Jpeg, Some(&dir)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn clipboard_process_failure_and_timeout_return_without_hanging() {
        assert_eq!(
            read("sh", &["-c", "printf clipboard"]).await,
            Some(b"clipboard".to_vec())
        );
        assert_eq!(read("sh", &["-c", "exit 1"]).await, None);
        assert_eq!(read("sh", &["-c", "exec sleep 10"]).await, None);
    }

    #[test]
    fn file_manager_selection_skips_comments_and_empty_lines() {
        assert_eq!(
            uri_paths("# files\r\nfile:///tmp/a%20b.png\r\n\r\nfile:///tmp/a.svg\r\n"),
            "file:///tmp/a%20b.png file:///tmp/a.svg"
        );
    }
}
