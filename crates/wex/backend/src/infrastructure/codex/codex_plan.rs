//! Read Codex's recorded plan limits without starting a provider process.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::domain::plan_usage::{PlanUsage, PlanWindow};

const FETCH_DEADLINE: Duration = Duration::from_secs(15);
const RATE_LIMITS_ID: u64 = 2;

/// One rollout line: `{"type":"event_msg","payload":{"type":"token_count","rate_limits":{..}}}`.
/// Only the fields read here; anything else (and any other line type) is ignored.
#[derive(Deserialize)]
struct RolloutLine {
    /// When Codex wrote the line (`2026-11-21T00:12:09.000Z`).
    timestamp: Option<String>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    rate_limits: Option<RateLimits>,
}

#[derive(Deserialize)]
struct RateLimits {
    primary: Option<Window>,
    secondary: Option<Window>,
}

#[derive(Deserialize)]
struct Window {
    #[serde(alias = "usedPercent")]
    used_percent: f64,
    #[serde(alias = "windowDurationMins")]
    window_minutes: u64,
    #[serde(alias = "resetsAt")]
    resets_at: Option<u64>,
}

impl Window {
    /// A window the CLI reported sensibly; a nonsense percentage is dropped, not clamped.
    fn usage(&self) -> Option<PlanWindow> {
        if !(0.0..=100.0).contains(&self.used_percent) {
            return None;
        }
        Some(PlanWindow {
            window: match self.window_minutes {
                300 => "five_hour".to_owned(),
                10080 => "seven_day".to_owned(),
                n => format!("{n}m"),
            },
            utilization: self.used_percent / 100.0,
            resets_at: self.resets_at,
        })
    }
}

fn plan_from_limits(limits: RateLimits) -> Option<PlanUsage> {
    let mut windows: Vec<PlanWindow> = [limits.primary, limits.secondary]
        .into_iter()
        .flatten()
        .filter_map(|w| w.usage())
        .collect();
    windows.sort_by(|a, b| b.utilization.total_cmp(&a.utilization));
    let mut it = windows.into_iter();
    let busy = it.next()?;
    Some(PlanUsage {
        window: busy.window,
        utilization: busy.utilization,
        resets_at: busy.resets_at,
        other: it.next(),
    })
}

/// The busiest window (highest utilization) of a `token_count` line, as
/// `claude::plan_of` picks Claude's, with the second window carried alongside so the UI
/// can show both. Invalid or missing windows do not hide a usable one.
pub fn plan_from_line(line: &str) -> Option<PlanUsage> {
    plan_and_time_from_line(line).map(|(plan, _)| plan)
}

/// [`plan_from_line`] with the line's own time (epoch seconds) when it gives one.
fn plan_and_time_from_line(line: &str) -> Option<(PlanUsage, Option<u64>)> {
    let line = serde_json::from_str::<RolloutLine>(line).ok()?;
    let at = line.timestamp.as_deref().and_then(kael_shared::domain::utc::parse_utc);
    Some((plan_from_limits(line.payload?.rate_limits?)?, at))
}

#[derive(Deserialize)]
struct RpcResponse {
    id: Option<u64>,
    result: Option<RpcResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RpcResult {
    rate_limits: Option<RateLimits>,
    /// The service's own word on whether the plan may still be used now (`false` once a free
    /// or paid allowance is used up), which the percentages alone may not show.
    ordinary_usage_allowed: Option<bool>,
}

/// Parse one stdout line of `codex app-server` for the `account/rateLimits/read` response. When
/// the service says the plan may not be used now, the reading is full whatever its percentages
/// say, so routing and workers leave Codex until the window resets.
pub fn plan_from_rate_limits_response(line: &str) -> Option<PlanUsage> {
    let resp: RpcResponse = serde_json::from_str(line).ok()?;
    if resp.id != Some(RATE_LIMITS_ID) {
        return None;
    }
    let result = resp.result?;
    let plan = result.rate_limits.and_then(plan_from_limits);
    if result.ordinary_usage_allowed != Some(false) {
        return plan;
    }
    Some(match plan {
        Some(plan) => PlanUsage { utilization: 1.0, ..plan },
        None => PlanUsage::single("plan", 1.0, None),
    })
}

/// The limits need no plugin, so where a version of one is to stay, the server has none.
fn rate_limits_args(keeps_versions: bool) -> &'static [&'static str] {
    let all = &super::starts::WITHOUT_PLUGINS;
    if keeps_versions { all } else { &all[..1] }
}

/// Ask `codex app-server` for its current rate limits (no tokens spent). Used when rollout
/// files carry no current rate-limit reading (e.g. a custom `model_provider`).
pub async fn fetch(bin: &str) -> Option<PlanUsage> {
    let mut child = Command::new(bin)
        .args(rate_limits_args(super::starts::keeps_versions(&std::env::temp_dir())))
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let request = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"kael","version":"0.1.0"}}}"#, "\n",
        r#"{"jsonrpc":"2.0","method":"initialized"}"#, "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"account/rateLimits/read","params":{"excludeResetCreditDetails":true}}"#, "\n",
    );
    let read = async {
        stdin.write_all(request.as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(plan) = plan_from_rate_limits_response(&line) {
                return Some(plan);
            }
            if serde_json::from_str::<RpcResponse>(&line).is_ok_and(|r| r.id == Some(RATE_LIMITS_ID)) {
                return None;
            }
        }
        None
    };
    let result = tokio::time::timeout(FETCH_DEADLINE, read).await.ok().flatten();
    drop(stdin);
    let _ = child.kill().await;
    result
}

/// Read at most a few of the most recently modified rollouts. A recent session
/// may contain no usage yet, so older candidates can still supply a useful plan.
/// The reading is timed by its own line's `timestamp`, falling back to the file's
/// modification time: a session that keeps writing other lines (a long turn, a resumed
/// session) would otherwise make an old reading look new.
pub fn latest_plan_in(sessions_dir: &Path) -> Option<(PlanUsage, SystemTime)> {
    fn collect(dir: &Path, depth: usize, files: &mut Vec<(SystemTime, PathBuf)>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if depth > 0 && kind.is_dir() {
                collect(&entry.path(), depth - 1, files);
            } else if depth == 0 && kind.is_file() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("rollout-") && name.ends_with(".jsonl") {
                    if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                        files.push((modified, entry.path()));
                    }
                }
            }
        }
    }

    let mut files = Vec::new();
    collect(sessions_dir, 3, &mut files);
    files.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (modified, path) in files.into_iter().take(5) {
        let Ok(file) = File::open(path) else { continue };
        let last = super::rollout_tail::last_line_with(file, plan_and_time_from_line);
        if let Some((plan, at)) = last {
            let at = at.map_or(modified, |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s)).min(modified);
            return Some((plan, at));
        }
    }
    None
}

/// Resolve Codex's session directory from its configured home or the user's
/// home, matching the CLI's default without invoking it.
pub fn latest_plan() -> Option<(PlanUsage, SystemTime)> {
    latest_plan_in(&codex_home()?.join("sessions"))
}

/// `$CODEX_HOME`, else `~/.codex`.
pub fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|s| !s.is_empty()).map(|h| PathBuf::from(h).join(".codex")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_limits_are_asked_without_plugins_where_versions_stay() {
        assert_eq!(rate_limits_args(true), ["app-server", "--disable", "plugins"]);
        assert_eq!(rate_limits_args(false), ["app-server"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_yes_to_a_plugin_keeps_plugins_out_of_the_server_for_the_limits() {
        let home = kael_testkit::temp_folder::Dir::new();
        let codex = home.path().join("codex");
        fs::write(&codex, "#!/bin/sh\necho \"$*\" >> \"$0.asked\"\n").unwrap();
        fs::set_permissions(&codex, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let test = "infrastructure::codex::codex_plan::tests::asks_for_the_limits";
        let ran = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", test, "--ignored", "--nocapture"]).env("HOME", home.path()).env("KAEL_CONFIG_DIR", home.path().join("kael")).env("CODEX_BIN", &codex).output().unwrap();
        assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(fs::read_to_string(home.path().join("codex.asked")).unwrap(), "app-server\napp-server --disable plugins\n");
    }

    #[tokio::test]
    #[ignore = "run by a_yes_to_a_plugin_keeps_plugins_out_of_the_server_for_the_limits"]
    async fn asks_for_the_limits() {
        let (codex, kael) = (std::env::var("CODEX_BIN").unwrap(), PathBuf::from(std::env::var_os("KAEL_CONFIG_DIR").unwrap()));
        assert_eq!(fetch(&codex).await, None);
        crate::infrastructure::plugin_list::expect(&kael, crate::infrastructure::mcp_list::Provider::Codex, "demo@shop").unwrap();
        assert_eq!(fetch(&codex).await, None);
    }

    const SAMPLE: &str = r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":15.0,"window_minutes":300,"resets_at":1795124089},"secondary":{"used_percent":21.0,"window_minutes":10080,"resets_at":1795508228}}}}"#;

    fn temp_dir() -> PathBuf {
        kael_testkit::scratch_dir::unique_scratch_dir("codex-plan", "t")
    }

    #[test]
    fn parses_busiest_window() {
        let plan = plan_from_line(SAMPLE).unwrap();
        assert_eq!(plan.window, "seven_day");
        assert_eq!(plan.utilization, 0.21);
        assert_eq!(plan.resets_at, Some(1795508228));
        let other = plan.other.as_ref().unwrap();
        assert_eq!(other.window, "five_hour");
        assert_eq!(other.utilization, 0.15);
        assert_eq!(other.resets_at, Some(1795124089));
    }

    #[test]
    fn handles_null_and_bad_lines() {
        let line = r#"{"payload":{"rate_limits":{"primary":null,"secondary":{"used_percent":12,"window_minutes":42}}}}"#;
        let plan = plan_from_line(line).unwrap();
        assert_eq!(plan.window, "42m");
        assert_eq!(plan.resets_at, None);
        assert!(plan_from_line("not json").is_none());
        assert!(plan_from_line(r#"{"payload":{"rate_limits":{"primary":null}}}"#).is_none());
        assert!(plan_from_line(r#"{"payload":{"type":"agent_message"}}"#).is_none());
        let over = r#"{"payload":{"rate_limits":{"primary":{"used_percent":150,"window_minutes":300}}}}"#;
        assert!(plan_from_line(over).is_none());
    }

    #[test]
    fn newest_file_and_last_valid_line_win() {
        let root = temp_dir();
        let day = root.join("2026/11/20");
        fs::create_dir_all(&day).unwrap();
        let old = day.join("rollout-old.jsonl");
        let new = day.join("rollout-new.jsonl");
        fs::write(&old, SAMPLE).unwrap();
        let last = r#"{"payload":{"rate_limits":{"primary":{"used_percent":30,"window_minutes":300}}}}"#;
        fs::write(&new, format!("{SAMPLE}\n{{bad json\n{last}\ninvalid\n")).unwrap();
        let old_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let new_time = SystemTime::UNIX_EPOCH + Duration::from_secs(2000);
        File::options().write(true).open(&old).unwrap().set_modified(old_time).unwrap();
        File::options().write(true).open(&new).unwrap().set_modified(new_time).unwrap();
        let (plan, observed) = latest_plan_in(&root).unwrap();
        assert_eq!(plan.window, "five_hour");
        assert_eq!(plan.utilization, 0.3);
        assert_eq!(observed, new_time);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_reading_is_timed_by_its_own_line_not_by_later_writes_to_the_file() {
        let root = temp_dir();
        let day = root.join("2026/11/21");
        fs::create_dir_all(&day).unwrap();
        let file = day.join("rollout-long.jsonl");
        let timed = SAMPLE.replacen('{', r#"{"timestamp":"2026-11-21T00:12:09.000Z","#, 1);
        let later = r#"{"timestamp":"2026-11-21T03:00:00.000Z","type":"response_item","payload":{"type":"message"}}"#;
        fs::write(&file, format!("{timed}\n{later}\n")).unwrap();
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_795_230_000);
        File::options().write(true).open(&file).unwrap().set_modified(written).unwrap();
        let (_, observed) = latest_plan_in(&root).unwrap();
        assert_eq!(observed, SystemTime::UNIX_EPOCH + Duration::from_secs(1_795_219_929), "the rate-limit line's own time");

        let ahead = timed.replace("2026-11-21T00:12:09.000Z", "2099-01-01T00:00:00.000Z");
        fs::write(&file, format!("{ahead}\n")).unwrap();
        File::options().write(true).open(&file).unwrap().set_modified(written).unwrap();
        assert_eq!(latest_plan_in(&root).unwrap().1, written, "a line time after the file's own is not believed");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_directory_is_empty() {
        let root = temp_dir();
        assert!(latest_plan_in(&root.join("missing")).is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_plan_the_service_no_longer_allows_reads_as_used_up() {
        let line = r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1795508228}},"ordinaryUsageAllowed":false}}"#;
        let plan = plan_from_rate_limits_response(line).unwrap();
        assert_eq!((plan.window.as_str(), plan.utilization, plan.resets_at), ("seven_day", 1.0, Some(1795508228)));
        let bare = plan_from_rate_limits_response(r#"{"id":2,"result":{"ordinaryUsageAllowed":false}}"#).unwrap();
        assert_eq!(bare.utilization, 1.0);
        let allowed = plan_from_rate_limits_response(r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":40,"windowDurationMins":300}},"ordinaryUsageAllowed":true}}"#).unwrap();
        assert_eq!(allowed.utilization, 0.4);
        assert!(plan_from_rate_limits_response(r#"{"id":2,"result":{"ordinaryUsageAllowed":true}}"#).is_none());
    }

    #[test]
    fn parses_app_server_rate_limits_response() {
        let line = r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":0,"windowDurationMins":43200,"resetsAt":1799913549},"secondary":null}}}"#;
        let plan = plan_from_rate_limits_response(line).unwrap();
        assert_eq!(plan.window, "43200m");
        assert_eq!(plan.utilization, 0.0);
        assert_eq!(plan.resets_at, Some(1799913549));
        assert!(plan.other.is_none());
        assert!(plan_from_rate_limits_response(r#"{"id":1,"result":{}}"#).is_none());
        assert!(plan_from_rate_limits_response(r#"{"id":2,"result":{"rateLimits":{"primary":null}}}"#).is_none());
    }
}
