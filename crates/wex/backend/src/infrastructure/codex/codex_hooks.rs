//! Giving Codex the person's yes to a plugin's hooks, as its own `/hooks` does: Codex says how it
//! knows each hook, and is told to trust those that the person saw.
//!
//! VERIFIED against codex 0.180.0 (2026-12-25, `codex app-server`): `hooks/list` for a thread that
//! has the plugin on in its config names the hooks with a `currentHash`, also when the person has
//! the plugin off, and one with that as `hooks.state."<key>".trusted_hash` is `trusted` from then
//! on. The write goes to the person's `config.toml` and leaves the rest of it.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::infrastructure::plugin_list::CodexHook;

/// How long Codex may take for all of it.
const DEADLINE: Duration = Duration::from_secs(20);
/// What a plugin's commands call its folder.
const FOLDERS: [&str; 4] = ["${CLAUDE_PLUGIN_ROOT}", "${CODEX_PLUGIN_ROOT}", "${PLUGIN_ROOT}", "$CLAUDE_PLUGIN_ROOT"];

/// `codex app-server` while Kael asks it something.
struct Server {
    child: Child,
    to: ChildStdin,
    from: Receiver<String>,
    asked: u64,
    until: Instant,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(bin: &str) -> Result<Self, String> {
        let cannot = |e: std::io::Error| format!("codex can't be started ({e})");
        let mut child = Command::new(bin).arg("app-server").current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(cannot)?;
        let (Some(to), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err("codex can't be asked".into()) };
        let (tell, from) = std::sync::mpsc::channel();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).take_while(|line| tell.send(line.clone()).is_ok()).for_each(drop));
        let mut server = Self { child, to, from, asked: 0, until: Instant::now() + DEADLINE };
        server.ask("initialize", json!({ "clientInfo": { "name": "kael", "version": env!("CARGO_PKG_VERSION") } }))?;
        server.send(&json!({ "jsonrpc": "2.0", "method": "initialized" }))?;
        Ok(server)
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.to, "{message}").and_then(|()| self.to.flush()).map_err(|_| "codex stopped".to_string())
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.asked += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": self.asked, "method": method, "params": params }))?;
        loop {
            let line = self.from.recv_timeout(self.until.saturating_duration_since(Instant::now())).map_err(|e| match e {
                RecvTimeoutError::Timeout => "codex didn't answer in time".to_string(),
                RecvTimeoutError::Disconnected => "codex stopped".to_string(),
            })?;
            let Ok(mut said) = serde_json::from_str::<Value>(&line) else { continue };
            if said["id"] != self.asked || said["method"].is_string() {
                continue;
            }
            return match said["error"]["message"].as_str() {
                Some(why) => Err(format!("codex says: {why}")),
                None => Ok(said["result"].take()),
            };
        }
    }

    /// The hooks of the plugin `id`, as a thread that has it on would run them.
    fn hooks(&mut self, id: &str) -> Result<Vec<Value>, String> {
        let folder = std::env::temp_dir();
        let mut plugins = Map::new();
        plugins.insert(id.into(), json!({ "enabled": true }));
        let thread = self.ask("thread/start", json!({ "cwd": folder, "ephemeral": true, "sandbox": "read-only", "approvalPolicy": "never", "config": { "plugins": plugins } }))?;
        let mut listed = self.ask("hooks/list", json!({ "threadId": thread["thread"]["id"] }))?;
        let all = listed["data"].as_array_mut().into_iter().flatten().filter_map(|place| place["hooks"].as_array_mut()).flatten();
        Ok(all.map(Value::take).filter(|hook| hook["pluginId"] == id).collect())
    }
}

/// Have Codex trust `shown`, hooks of the plugin `id` in `folder`: only those that it still has
/// with the command that the person saw.
pub fn trust(bin: &str, id: &str, folder: &Path, shown: &[CodexHook]) -> Result<(), String> {
    let mut server = Server::start(bin)?;
    let now = server.hooks(id)?;
    let mut trusted = Map::new();
    for hook in shown {
        let known = now.iter().find(|known| known["key"] == hook.key.as_str()).filter(|known| known["command"].as_str().is_some_and(|command| is_the_same(command, &hook.command, folder)));
        let hash = known.and_then(|known| known["currentHash"].as_str()).ok_or("codex has other hooks than the ones shown here")?;
        trusted.insert(hook.key.clone(), json!({ "trusted_hash": hash }));
    }
    server.ask("config/batchWrite", json!({ "edits": [{ "keyPath": "hooks.state", "value": trusted, "mergeStrategy": "upsert" }] }))?;
    let after = server.hooks(id)?;
    let is_trusted = |hook: &CodexHook| after.iter().any(|known| known["key"] == hook.key.as_str() && known["trustStatus"] == "trusted");
    if shown.iter().all(is_trusted) { Ok(()) } else { Err("codex didn't take the yes to its hooks: open codex, then /hooks".into()) }
}

/// Whether the `command` that Codex has is the one that was `shown`: Codex fills in the plugin's
/// folder.
fn is_the_same(command: &str, shown: &str, folder: &Path) -> bool {
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    [folder, real.as_path()].iter().any(|folder| {
        let plain = |text: &str| FOLDERS.iter().fold(text.to_string(), |text, name| text.replace(name, &folder.to_string_lossy()));
        plain(command) == plain(shown)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;

    /// A `codex` that knows one hook, `command` of the plugin `demo@m`, and trusts it once told.
    fn codex(at: &Path, command: &str) -> String {
        let script = r#"#!/bin/sh
trust=untrusted
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialized"'*) continue ;;
    *thread/start*) result='{"thread":{"id":"t"}}' ;;
    *hooks/list*) result='{"data":[{"hooks":[{"key":"k","pluginId":"demo@m","command":"COMMAND","currentHash":"sha256:1","trustStatus":"'$trust'"}]}]}' ;;
    *batchWrite*trusted_hash*sha256:1*) trust=trusted; result='{"status":"ok"}' ;;
    *) result='{}' ;;
  esac
  echo '{"method":"note","params":{}}'
  printf '{"id":%s,"result":%s}\n' "$id" "$result"
done
"#;
        let bin = at.join("codex");
        std::fs::write(&bin, script.replace("COMMAND", command)).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        bin.to_string_lossy().into_owned()
    }

    fn shown(key: &str, command: &str) -> [CodexHook; 1] {
        [CodexHook { key: key.into(), command: command.into() }]
    }

    #[test]
    fn codex_trusts_only_the_hooks_that_the_person_saw() {
        let at = Dir::new();
        let bin = codex(at.path(), "/cache/demo/run.sh $HOME");
        let trust = |hooks: &[CodexHook]| trust(&bin, "demo@m", Path::new("/cache/demo"), hooks);
        assert_eq!(trust(&shown("k", "${CLAUDE_PLUGIN_ROOT}/run.sh $HOME")), Ok(()));
        for other in [shown("k", "/cache/demo/other.sh"), shown("j", "${CLAUDE_PLUGIN_ROOT}/run.sh $HOME")] {
            assert!(trust(&other).unwrap_err().contains("other hooks than the ones shown"));
        }
    }

    #[test]
    fn a_codex_that_does_not_answer_is_named() {
        let trust = |bin: &str| trust(bin, "demo@m", Path::new("/x"), &shown("k", "x")).unwrap_err();
        assert!(trust("/no/such/codex").contains("can't be started"));
        assert_eq!(trust("true"), "codex stopped");
    }

    /// `CODEX_HOME` has to be a scratch one with the plugin of `KAEL_PLUGIN` (`id=folder=key=command`).
    #[test]
    #[ignore = "needs a real codex and a scratch CODEX_HOME"]
    fn the_real_codex_takes_the_yes() {
        let plugin = std::env::var("KAEL_PLUGIN").unwrap();
        let [id, folder, key, command] = plugin.splitn(4, '=').collect::<Vec<_>>().try_into().unwrap();
        trust("codex", id, Path::new(folder), &shown(key, command)).unwrap();
    }
}
