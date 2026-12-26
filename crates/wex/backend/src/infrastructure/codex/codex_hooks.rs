//! Giving Codex the person's yes to a plugin's hooks, as its own `/hooks` does: Codex says how it
//! knows each hook, and is told to trust those that the person saw.
//!
//! VERIFIED against codex 0.180.0 (2026-12-26, `codex app-server`): `hooks/list` for a folder names the
//! hooks of the plugins that are on in the server's config with a `currentHash`, and one with that as
//! `hooks.state."<key>".trusted_hash` is `trusted` from then on. The write goes to the person's
//! `config.toml` and leaves the rest of it. No thread is started, so nothing of a plugin is.
//!
//! Once a hook ran, Codex runs none of the plugin's when a file of the plugin is another one. The server
//! adds a `trusted_content_hash` of all of the plugin as it was at `hooks/list`, and with that they run
//! again. It adds none for the hooks of a thread, nor where it started without plugins. 0.167.0 and
//! 0.175.0 do the same; 0.150.0 knows no such hash and looks at the hooks alone.

use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::codex_plan::codex_home;
use super::starts::quoted;
use crate::infrastructure::plugin_list::{CodexHook, Files};
use crate::infrastructure::process::process_group::Registered;
use kael_shared::infrastructure::platform;

/// How long Codex may take for all of it.
const DEADLINE: Duration = Duration::from_secs(10);
/// What a plugin's commands call its folder, and the one that Codex keeps for its data.
/// FOUND with codex 0.180.0 (2026-12-25): it fills in these and no others.
const ROOTS: [&str; 2] = ["${CLAUDE_PLUGIN_ROOT}", "${PLUGIN_ROOT}"];
const DATA: [&str; 2] = ["${CLAUDE_PLUGIN_DATA}", "${PLUGIN_DATA}"];

/// `codex app-server` while Kael asks it something.
struct Server {
    child: Child,
    to: ChildStdin,
    from: Receiver<String>,
    asked: u64,
    until: Instant,
    _registered: Registered,
}

impl Drop for Server {
    fn drop(&mut self) {
        platform::kill_tree(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Started with the plugin `id` on. A server with plugins gets the marketplaces anew that are
    /// repositories, and their plugins with them, so this one reaches nothing outside of the computer.
    fn start(bin: &str, id: &str) -> Result<Self, String> {
        const NOWHERE: &str = "http://127.0.0.1:9";
        const PROXIES: [&str; 6] = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "https_proxy", "http_proxy", "all_proxy"];
        let cannot = |e: std::io::Error| format!("it can't be started ({e})");
        let mut command = Command::new(bin);
        command.args(["app-server", "--enable", "plugins", "-c", &format!("plugins={{{}={{enabled=true}}}}", quoted(id))]);
        command.envs(PROXIES.map(|name| (name, NOWHERE))).envs(["NO_PROXY", "no_proxy"].map(|name| (name, ""))).env("GIT_ALLOW_PROTOCOL", "none");
        command.current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().map_err(cannot)?;
        let registered = Registered::new(child.id());
        let (Some(to), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err("it can't be asked".into()) };
        let (tell, from) = std::sync::mpsc::channel();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).take_while(|line| tell.send(line.clone()).is_ok()).for_each(drop));
        let mut server = Self { child, to, from, asked: 0, until: Instant::now() + DEADLINE, _registered: registered };
        server.ask("initialize", json!({ "clientInfo": { "name": "kael", "version": env!("CARGO_PKG_VERSION") } }))?;
        server.send(&json!({ "jsonrpc": "2.0", "method": "initialized" }))?;
        Ok(server)
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.to, "{message}").and_then(|()| self.to.flush()).map_err(|_| "it stopped".to_string())
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.asked += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": self.asked, "method": method, "params": params }))?;
        loop {
            let line = self.from.recv_timeout(self.until.saturating_duration_since(Instant::now())).map_err(|e| match e {
                RecvTimeoutError::Timeout => "it didn't answer in time".to_string(),
                RecvTimeoutError::Disconnected => "it stopped".to_string(),
            })?;
            let Ok(mut said) = serde_json::from_str::<Value>(&line) else { continue };
            if said["id"] != self.asked || said["method"].is_string() {
                continue;
            }
            return match said["error"]["message"].as_str() {
                Some(why) => Err(format!("it says: {why}")),
                None => Ok(said["result"].take()),
            };
        }
    }

    /// The hooks of the plugin `id`.
    fn hooks(&mut self, id: &str) -> Result<Vec<Value>, String> {
        let mut listed = self.ask("hooks/list", json!({ "cwds": [std::env::temp_dir()] }))?;
        let all = listed["data"].as_array_mut().into_iter().flatten().filter_map(|place| place["hooks"].as_array_mut()).flatten();
        Ok(all.map(Value::take).filter(|hook| hook["pluginId"] == id).collect())
    }
}

/// Have Codex trust `shown`, the hooks of the plugin `id` with these files: only when it still
/// has each with the command that the person saw, and all of the files as they saw them.
pub fn trust(bin: &str, id: &str, files: &Files, shown: &[CodexHook]) -> Result<(), String> {
    let _alone = codex_home().and_then(|home| alone(&home));
    let mut server = Server::start(bin, id)?;
    let now = server.hooks(id)?;
    if !files.are_the_same_now(server.until) {
        return Err("its files changed, or can't be read".into());
    }
    let mut trusted = Map::new();
    for hook in shown {
        let known = now.iter().find(|known| known["key"] == hook.key.as_str()).filter(|known| known["command"].as_str().is_some_and(|command| is_the_same(command, &hook.command, id, &files.folder)));
        let hash = known.and_then(|known| known["currentHash"].as_str()).ok_or("it has other hooks than the ones shown here")?;
        trusted.insert(hook.key.clone(), json!({ "trusted_hash": hash }));
    }
    server.ask("config/batchWrite", json!({ "edits": [{ "keyPath": "hooks.state", "value": trusted, "mergeStrategy": "upsert" }], "reloadUserConfig": true }))?;
    let after = server.hooks(id)?;
    let is_trusted = |hook: &CodexHook| after.iter().any(|known| known["key"] == hook.key.as_str() && known["trustStatus"] == "trusted");
    if shown.iter().all(is_trusted) { Ok(()) } else { Err("it didn't take the yes to its hooks. You can say it there, with /hooks in codex".into()) }
}

/// Wait until no other Kael gives Codex a yes, since each writes what it read before; not longer than
/// one may take. `None` where a folder can't be locked.
fn alone(home: &Path) -> Option<File> {
    let (folder, until) = (File::open(home).ok()?, Instant::now() + DEADLINE);
    loop {
        match folder.try_lock() {
            Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => return Some(folder),
        }
    }
}

/// Whether the `command` that Codex has of the plugin `id` is the one that was `shown`: Codex fills
/// in the plugin's folder, `plugins/cache/<marketplace>/<name>/<version>`, and the one for its data,
/// `plugins/data/<name>-<marketplace>`.
fn is_the_same(command: &str, shown: &str, id: &str, folder: &Path) -> bool {
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    [folder, real.as_path()].iter().any(|folder| {
        let data = folder.ancestors().nth(4).map(|plugins| plugins.join("data").join(id.replacen('@', "-", 1))).unwrap_or_default();
        let put = |text: String, names: [&str; 2], at: &Path| names.iter().fold(text, |text, name| text.replace(name, &at.to_string_lossy()));
        let plain = |text: &str| put(put(text.into(), ROOTS, folder), DATA, &data);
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
    *hooks/list*) result='{"data":[{"hooks":[{"key":"k","pluginId":"demo@m","command":"COMMAND","currentHash":"sha256:1","trustStatus":"'$trust'"}]}]}' ;;
    *batchWrite*trusted_hash*sha256:1*)
      case "$line" in *'"mergeStrategy":"upsert"'*) trust=trusted ;; esac
      result='{"status":"ok"}' ;;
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

    fn files(folder: &Path) -> Files {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("run.sh"), "as shown").unwrap();
        let mut files = Files { folder: folder.into(), parts: Default::default(), whole: Default::default() };
        files.look_at_all(Instant::now() + DEADLINE);
        files
    }

    #[test]
    fn codex_trusts_only_the_hooks_that_the_person_saw() {
        let at = Dir::new();
        let folder = at.path().join("c/plugins/cache/demo/m/1");
        let files = files(&folder);
        let runs = |command: &str| codex(at.path(), &command.replace("/c/", &format!("{}/c/", at.path().display())));
        let trust = |bin: &str, hooks: &[CodexHook]| trust(bin, "demo@m", &files, hooks);
        let as_shown = shown("k", "${CLAUDE_PLUGIN_ROOT}/run.sh $HOME");
        assert_eq!(trust(&runs("/c/plugins/cache/demo/m/1/run.sh $HOME"), &as_shown), Ok(()));
        let with_data = runs("/c/plugins/cache/demo/m/1/run.sh /c/plugins/data/demo-m/x");
        assert_eq!(trust(&with_data, &shown("k", "${PLUGIN_ROOT}/run.sh ${CLAUDE_PLUGIN_DATA}/x")), Ok(()));
        let bin = runs("/c/plugins/cache/demo/m/1/run.sh $HOME");
        for other in [shown("k", "/cache/demo/other.sh"), shown("j", "${CLAUDE_PLUGIN_ROOT}/run.sh $HOME")] {
            assert!(trust(&bin, &other).unwrap_err().contains("other hooks than the ones shown"));
        }
        std::fs::write(folder.join("run.sh"), "another").unwrap();
        assert!(trust(&bin, &as_shown).unwrap_err().contains("its files changed"), "the hooks are the same, and what they run isn't");
    }

    #[test]
    fn two_kaels_give_codex_a_yes_one_after_the_other() {
        let at = Dir::new();
        let first = alone(at.path()).unwrap();
        let home = at.path().to_path_buf();
        let second = std::thread::spawn(move || alone(&home).is_some());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!second.is_finished());
        drop(first);
        assert!(second.join().unwrap());
        assert!(alone(&at.path().join("none")).is_none());
    }

    #[test]
    fn a_yes_that_codex_did_not_take_is_said() {
        let at = Dir::new();
        let folder = at.path().join("m/1");
        let bin = codex(at.path(), &format!("{}/run.sh", folder.display()));
        std::fs::write(&bin, std::fs::read_to_string(&bin).unwrap().replace("trust=trusted ;;", ": ;;")).unwrap();
        let said = trust(&bin, "demo@m", &files(&folder), &shown("k", "${PLUGIN_ROOT}/run.sh"));
        assert_eq!(said, Err("it didn't take the yes to its hooks. You can say it there, with /hooks in codex".into()));
    }

    #[test]
    fn a_codex_that_does_not_answer_is_named() {
        let at = Dir::new();
        let trust = |bin: &str| trust(bin, "demo@m", &files(&at.path().join("x")), &shown("k", "x")).unwrap_err();
        assert!(trust("/no/such/codex").contains("can't be started"));
        assert_eq!(trust("true"), "it stopped");
    }

    /// `CODEX_HOME` has to be a scratch one with the plugin of `KAEL_PLUGIN` (`id=folder=key=command`).
    #[test]
    #[ignore = "needs a real codex and a scratch CODEX_HOME"]
    fn the_real_codex_takes_the_yes() {
        let plugin = std::env::var("KAEL_PLUGIN").unwrap();
        let [id, folder, key, command] = plugin.splitn(4, '=').collect::<Vec<_>>().try_into().unwrap();
        let mut files = Files { folder: folder.into(), parts: Default::default(), whole: Default::default() };
        files.look_at_all(Instant::now() + DEADLINE);
        trust("codex", id, &files, &shown(key, command)).unwrap();
    }
}
