//! Building a revision and the working tree, and running a program in an isolated environment.

use super::mask::{mask, Snapshot};
use crate::pty_ux::fakes::fake_claude_script;
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const RUN_TIMEOUT: Duration = Duration::from_secs(60);

/// The channel `rust-toolchain.toml` of `root` pins, so both builds use one compiler.
fn pinned_toolchain(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("rust-toolchain.toml")).ok()?;
    text.lines().find(|l| l.trim().starts_with("channel")).and_then(|l| l.split_once('=')).map(|(_, v)| v.trim().trim_matches('"').to_string())
}

/// Build the binaries of `source` with the developer's own toolchain (a build runs nothing of
/// ours), offline, into the source's own `target/`. Only the runs of the built programs are hermetic.
pub(super) fn build(source: &Path) -> Result<()> {
    let mut command = Command::new("cargo");
    command.args(["build", "--bins"]).current_dir(source).env("CARGO_NET_OFFLINE", "true").env("CARGO_TARGET_DIR", source.join("target"));
    if let Some(toolchain) = pinned_toolchain(&crate::util::root()) {
        command.env("RUSTUP_TOOLCHAIN", toolchain);
    }
    let status = command.status().context("cargo")?;
    if !status.success() {
        bail!("Command '['cargo', 'build', '--bins']' returned non-zero exit status {}.", status.code().unwrap_or(-1));
    }
    Ok(())
}

/// Unpack the tree of `rev` into `directory`.
pub(super) fn export(rev: &str, directory: &Path, home: &Path) -> Result<()> {
    let clean = |command: &mut Command| {
        command.env("HOME", home).env("XDG_CONFIG_HOME", home).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null");
    };
    let mut archive = Command::new("git");
    archive.args(["archive", rev]).current_dir(crate::util::root()).stdout(Stdio::piped());
    clean(&mut archive);
    let mut archive = archive.spawn().context("git")?;
    let mut tar = Command::new("tar");
    tar.arg("-x").arg("-C").arg(directory).stdin(archive.stdout.take().context("git archive output")?);
    clean(&mut tar);
    let tar_status = tar.status().context("tar")?;
    if !archive.wait()?.success() {
        bail!("Command '['git', 'archive', '{rev}']' returned non-zero exit status.");
    }
    if !tar_status.success() {
        bail!("Command '['tar', '-x']' returned non-zero exit status.");
    }
    Ok(())
}

/// A folder holding a few real tools and the fake `claude`: the only `PATH` a run sees.
pub(super) fn make_bin(directory: &Path) -> Result<()> {
    std::fs::create_dir(directory)?;
    for name in ["sh", "git", "cat", "sed", "printf", "sleep", "env", "tail"] {
        let found = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(name)).find(|p| p.is_file());
        let Some(executable) = found else { bail!("required executable not found: {name}") };
        std::os::unix::fs::symlink(executable, directory.join(name))?;
    }
    let claude = directory.join("claude");
    std::fs::write(&claude, fake_claude_script())?;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// What a run's output looks like in text mode: universal newlines.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n")
}

fn reader(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        buffer
    })
}

/// Run `command` with `input` on its stdin, giving `(exit code, stdout, stderr)`; a run past the timeout is killed.
fn run_command(mut command: Command, input: &str) -> Result<(i32, String, String)> {
    let shown = format!("{:?}", command.get_program());
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| format!("cannot run {shown}"))?;
    let mut stdin = child.stdin.take().context("stdin")?;
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let (out, err) = (reader(child.stdout.take().context("stdout")?), reader(child.stderr.take().context("stderr")?));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > RUN_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Command '{shown}' timed out after {} seconds", RUN_TIMEOUT.as_secs());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let _ = writer.join();
    let code = status.code().unwrap_or_else(|| -status.signal().unwrap_or(0));
    Ok((code, text(&out.join().unwrap_or_default()), text(&err.join().unwrap_or_default())))
}

/// Every file under `dir` as `(relative path, path)`, in path order.
fn files_under(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, out);
            } else if path.is_file() {
                out.push((path.strip_prefix(base).unwrap_or(&path).to_path_buf(), path));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// What to run: the program, its arguments and its input, and where it runs.
pub(super) struct Case<'a> {
    pub binary: &'a Path,
    pub args: &'a [&'a str],
    pub input: Option<&'a str>,
    pub directory: &'a Path,
    pub fake_bin: &'a Path,
    pub url: &'a str,
    pub source: &'a Path,
    pub scratch: &'a Path,
}

/// Run one case in its own home, state, data and work folders; its exit code and snapshot.
pub(super) fn run_case(case: &Case) -> Result<(i32, Snapshot)> {
    let directory = case.directory;
    std::fs::create_dir(directory)?;
    for name in ["home", "state", "data", "work", "pids", "tmp"] {
        std::fs::create_dir(directory.join(name))?;
    }
    let sub = |name: &str| directory.join(name);
    let mut command = Command::new(case.binary);
    command.args(case.args).current_dir(sub("work")).env_clear();
    let vars = [
        ("PATH", case.fake_bin.to_string_lossy().into_owned()),
        ("HOME", sub("home").to_string_lossy().into_owned()),
        ("XDG_STATE_HOME", sub("state").to_string_lossy().into_owned()),
        ("XDG_DATA_HOME", sub("data").to_string_lossy().into_owned()),
        ("TMPDIR", sub("tmp").to_string_lossy().into_owned()),
        ("JEV_API_KEY", "test".into()),
        ("JEV_TYPESAFE_URL", case.url.into()),
        ("CLAUDE_BIN", case.fake_bin.join("claude").to_string_lossy().into_owned()),
        ("FAKE_PIDS", sub("pids").to_string_lossy().into_owned()),
        ("JEV_TIMEOUT_MS", "3000".into()),
        ("JEV_ROUTER_ENV", sub("home").join("empty.env").to_string_lossy().into_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
        ("LANG", "C.UTF-8".into()),
        ("TERM", "dumb".into()),
        ("NO_COLOR", "1".into()),
        ("JEV_DELEGATE_DAEMON", "off".into()),
    ];
    command.envs(vars);
    let (code, stdout, stderr) = run_command(command, case.input.unwrap_or(""))?;
    let shown = |p: &Path| p.to_string_lossy().into_owned();
    let paths = [
        (shown(&sub("home")), "<HOME>"),
        (shown(&sub("state")), "<STATE>"),
        (shown(&sub("data")), "<DATA>"),
        (shown(&sub("work")), "<WORK>"),
        (shown(&sub("pids")), "<PIDS>"),
        (shown(&sub("tmp")), "<TMPDIR>"),
        (shown(case.fake_bin), "<BIN>"),
        (shown(case.source), "<REPO>"),
        (shown(case.scratch), "<TMP>"),
    ];
    let mut snapshot = Snapshot::new();
    snapshot.insert("stdout".into(), mask(&stdout, &paths));
    snapshot.insert("stderr".into(), mask(&stderr, &paths));
    snapshot.insert("exit code".into(), code.to_string());
    for (relative, path) in files_under(&sub("state")) {
        let key = format!("state/{}", mask(&relative.to_string_lossy(), &paths));
        if snapshot.contains_key(&key) {
            bail!("duplicate masked state path: {key}");
        }
        snapshot.insert(key, mask(&String::from_utf8_lossy(&std::fs::read(&path)?), &paths));
    }
    Ok((code, snapshot))
}
