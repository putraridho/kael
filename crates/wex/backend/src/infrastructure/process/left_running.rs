//! What a turn's CLI left running after it exited. A CLI's shell tool may start each command in
//! its own session and process group (Claude Code does), and the shell exits as soon as a
//! backgrounded job is started, so the job is reparented to init and shares neither parent,
//! process group nor session with the CLI. What it still shares is the environment: every
//! turn's CLI gets a fresh [`MARK_VAR`], and once the CLI has exited, the person's own
//! processes that still carry it are what the turn left running.
//!
//! macOS hides the environment of its own system programs (`/bin/sleep`, `/bin/bash`), so a
//! job made only of those cannot show the mark. Such a process still counts when everything
//! else says it was left by the turn: it is the person's, it was orphaned, it started while the
//! turn ran, and the leader of its process group (the shell that started it) is gone.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The variable every turn's CLI, and so everything it starts, carries.
pub const MARK_VAR: &str = kael_shared::infrastructure::env_file::TURN_MARK;

/// How long helpers of the CLI (MCP servers and the like) get to exit after it did, before
/// what still carries the mark counts as left running.
const SETTLE: Duration = Duration::from_millis(300);

/// Longest command text kept for a group.
const COMMAND_CHARS: usize = 200;

/// One process group a turn left running, named by the command of its oldest process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftGroup {
    pub pgid: u32,
    pub command: String,
}

/// One of the person's processes, as far as it can be read.
#[derive(Debug, Clone, Default)]
struct Proc {
    pid: u32,
    pgid: u32,
    args: Vec<String>,
    /// `None` when the system does not show it.
    env: Option<Vec<String>>,
    /// Reparented to init: whatever started it is gone.
    orphan: bool,
    /// When it started, where that is known.
    started: Option<SystemTime>,
}

/// A mark no other turn of any Kael process has used.
pub fn new_mark() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{}-{nanos}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Whether an AI's turn runs this process, so that nobody is there to say yes. What a turn starts
/// carries the mark, and passes it on to what the person opens there later: a tmux server or an
/// editor of the AI's. So at a terminal the mark counts only while the Kael that made it is an
/// ancestor of this process.
#[must_use]
pub fn is_in_a_turn() -> bool {
    let mark = std::env::var_os(MARK_VAR).map(|mark| mark.to_string_lossy().into_owned());
    mark.is_some_and(|mark| counts(&mark, std::io::stdin().is_terminal(), std::process::id(), procs::parent))
}

/// What cannot be told counts.
fn counts(mark: &str, is_a_terminal: bool, me: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let Some(kael) = mark.split('-').next().and_then(|pid| pid.parse::<u32>().ok()).filter(|_| is_a_terminal) else { return true };
    let mut at = me;
    for _ in 0..MAX_ANCESTORS {
        match parent(at) {
            Some(pid) if pid == kael => return true,
            Some(0 | 1) => return false,
            Some(pid) => at = pid,
            None => return true,
        }
    }
    true
}

/// More than any chain of shells and programs has.
const MAX_ANCESTORS: usize = 1_000;

/// The process groups the turn marked with `mark`, started at `since`, left running, after the
/// CLI's helpers had [`SETTLE`] to go away. Orphans whose environment is hidden count only when
/// `hidden_too`: when the turn's own tool calls backgrounded something, so a turn does not claim
/// what another one running at the same time left. Empty where processes cannot be read (not
/// Linux or macOS).
pub async fn left_after_exit(mark: &str, since: SystemTime, hidden_too: bool) -> Vec<LeftGroup> {
    let scan = |mark: String| tokio::task::spawn_blocking(move || left_groups(&mark, since, hidden_too));
    let first = scan(mark.to_string()).await.unwrap_or_default();
    if first.is_empty() {
        return first;
    }
    tokio::time::sleep(SETTLE).await;
    let second = scan(mark.to_string()).await.unwrap_or_default();
    second.into_iter().filter(|g| first.iter().any(|f| f.pgid == g.pgid)).collect()
}

/// [`pick`] over the person's processes right now.
pub fn left_groups(mark: &str, since: SystemTime, hidden_too: bool) -> Vec<LeftGroup> {
    let me = std::process::id();
    let procs: Vec<Proc> = procs::all_pids().into_iter().filter(|&p| p != me && p > 1).filter_map(procs::read).collect();
    pick(&procs, mark, since, hidden_too)
}

/// The process groups holding a process marked with `mark`, or (when `hidden_too`) an orphan
/// whose environment is hidden, that started at or after `since` and whose group leader is
/// gone. Each is named by the command of its oldest process, in pgid order.
fn pick(procs: &[Proc], mark: &str, since: SystemTime, hidden_too: bool) -> Vec<LeftGroup> {
    let want = format!("{MARK_VAR}={mark}");
    let alive = |pid: u32| procs.iter().any(|p| p.pid == pid);
    let left = |p: &Proc| match &p.env {
        Some(env) => env.contains(&want),
        None => hidden_too && p.orphan && p.pid != p.pgid && !alive(p.pgid) && p.started.is_some_and(|s| s >= since),
    };
    let mut pgids: Vec<u32> = procs.iter().filter(|p| left(p)).map(|p| p.pgid).collect();
    pgids.sort_unstable();
    pgids.dedup();
    pgids
        .into_iter()
        .map(|pgid| {
            let oldest = procs.iter().filter(|p| p.pgid == pgid).min_by_key(|p| p.pid);
            LeftGroup { pgid, command: oldest.map(|p| command_text(&p.args)).unwrap_or_default() }
        })
        .collect()
}

/// `args` as one line, at most [`COMMAND_CHARS`] long.
fn command_text(args: &[String]) -> String {
    let line = args.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect::<Vec<_>>().join(" ");
    if line.chars().count() <= COMMAND_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(COMMAND_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// NUL-separated strings, without the empty ones.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn nul_strings(bytes: &[u8]) -> Vec<String> {
    bytes.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect()
}

/// macOS `KERN_PROCARGS2` reply: the argument count, the executable path, NUL padding, the
/// arguments, then the environment (left out for the system's own programs).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_procargs2(buf: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let argc = usize::try_from(i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &buf[4..];
    let path_end = rest.iter().position(|b| *b == 0)?;
    let mut fields = rest[path_end..].split(|b| *b == 0).skip_while(|s| s.is_empty());
    let args: Vec<String> = fields.by_ref().take(argc).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    let env = fields.take_while(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    Some((args, env))
}

#[cfg(target_os = "linux")]
mod procs {
    use std::os::unix::fs::MetadataExt;

    pub fn all_pids() -> Vec<u32> {
        std::fs::read_dir("/proc").map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()).unwrap_or_default()
    }

    pub fn parent(pid: u32) -> Option<u32> {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        status.lines().find_map(|line| line.strip_prefix("PPid:"))?.trim().parse().ok()
    }

    /// The person's own process `pid`. Linux shows their processes' environment, so the mark
    /// alone decides and nothing else is read.
    pub fn read(pid: u32) -> Option<super::Proc> {
        // SAFETY: getuid cannot fail.
        if std::fs::metadata(format!("/proc/{pid}")).ok()?.uid() != unsafe { libc::getuid() } {
            return None;
        }
        let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        let args = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        // SAFETY: getpgid only reads the process table.
        let pgid = u32::try_from(unsafe { libc::getpgid(libc::pid_t::try_from(pid).ok()?) }).ok().filter(|&p| p > 0)?;
        Some(super::Proc { pid, pgid, args: super::nul_strings(&args), env: Some(super::nul_strings(&env)), ..Default::default() })
    }
}

#[cfg(target_os = "macos")]
mod procs {
    use std::time::{Duration, UNIX_EPOCH};

    pub fn all_pids() -> Vec<u32> {
        // SAFETY: a null buffer asks for the count; the second call fills at most `bytes`.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        let Ok(count) = usize::try_from(count) else { return Vec::new() };
        let mut pids: Vec<libc::c_int> = vec![0; count + 64];
        let bytes = libc::c_int::try_from(pids.len() * std::mem::size_of::<libc::c_int>()).unwrap_or(libc::c_int::MAX);
        let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        let got = usize::try_from(got).unwrap_or(0).min(pids.len());
        pids[..got].iter().filter_map(|&p| u32::try_from(p).ok()).collect()
    }

    fn info(pid: u32) -> Option<libc::proc_bsdinfo> {
        // SAFETY: proc_bsdinfo is plain data, filled by the call up to its size.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
        let got = unsafe { libc::proc_pidinfo(libc::c_int::try_from(pid).ok()?, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
        (got == size).then_some(info)
    }

    /// `None` too for a process of another user, such as the `login` a terminal window starts.
    pub fn parent(pid: u32) -> Option<u32> {
        info(pid).map(|info| info.pbi_ppid)
    }

    /// The person's own process `pid`, unless it is a zombie or cannot be read.
    pub fn read(pid: u32) -> Option<super::Proc> {
        let c_pid = libc::c_int::try_from(pid).ok()?;
        let info = info(pid)?;
        // SAFETY: getuid cannot fail.
        if info.pbi_uid != unsafe { libc::getuid() } || info.pbi_status == libc::SZOMB {
            return None;
        }
        let (args, env) = args_and_env(c_pid)?;
        let started = UNIX_EPOCH + Duration::from_secs(info.pbi_start_tvsec) + Duration::from_micros(info.pbi_start_tvusec);
        Some(super::Proc { pid, pgid: info.pbi_pgid, args, env: (!env.is_empty()).then_some(env), orphan: info.pbi_ppid == 1, started: Some(started) })
    }

    fn args_and_env(pid: libc::c_int) -> Option<(Vec<String>, Vec<String>)> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size: libc::size_t = 0;
        // SAFETY: a null buffer asks for the size; the second call writes at most `size` bytes.
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size];
        if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
            return None;
        }
        buf.truncate(size);
        super::parse_procargs2(&buf)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod procs {
    pub fn all_pids() -> Vec<u32> {
        Vec::new()
    }

    pub fn parent(_pid: u32) -> Option<u32> {
        None
    }

    pub fn read(_pid: u32) -> Option<super::Proc> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, pgid: u32, args: &str, env: Option<&[&str]>) -> Proc {
        Proc { pid, pgid, args: args.split(' ').map(String::from).collect(), env: env.map(|e| e.iter().map(|s| s.to_string()).collect()), orphan: true, started: Some(UNIX_EPOCH + Duration::from_secs(100)) }
    }

    #[test]
    fn marks_differ_from_turn_to_turn() {
        assert_ne!(new_mark(), new_mark());
    }

    #[test]
    fn a_mark_counts_at_a_terminal_only_below_the_kael_that_made_it() {
        let parents = |pid: u32| match pid { 50 => Some(40), 40 => Some(30), 30 => Some(1), 60 => Some(61), 61 => Some(61), _ => None };
        assert!(counts("30-0-1", true, 50, parents), "the AI's shell started it, in a terminal of its own");
        assert!(!counts("7-0-1", true, 50, parents), "a window of a tmux server that the AI started");
        assert!(counts("7-0-1", false, 50, parents), "nobody types there");
        assert!(counts("x", true, 50, parents) && counts("7-0-1", true, 99, parents) && counts("7-0-1", true, 60, parents), "what cannot be told counts");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_process_knows_its_parent() {
        // SAFETY: getppid cannot fail.
        let parent = u32::try_from(unsafe { libc::getppid() }).unwrap();
        assert_eq!(procs::parent(std::process::id()), Some(parent));
        assert!(counts(&format!("{parent}-0-1"), true, std::process::id(), procs::parent));
    }

    #[test]
    fn marked_groups_are_named_by_their_oldest_process() {
        let since = UNIX_EPOCH + Duration::from_secs(50);
        let procs = [
            proc(20, 10, "bash loop.sh", None),
            proc(30, 10, "node claude -p", Some(&["KAEL_TURN=t1"])),
            proc(40, 40, "node vite", Some(&["KAEL_TURN=t2"])),
            proc(50, 50, "node other", Some(&["HOME=/h"])),
        ];
        assert_eq!(pick(&procs, "t1", since, true), [LeftGroup { pgid: 10, command: "bash loop.sh".into() }]);
        assert_eq!(pick(&procs, "t2", since, true), [LeftGroup { pgid: 10, command: "bash loop.sh".into() }, LeftGroup { pgid: 40, command: "node vite".into() }], "the hidden orphan counts on its own");
    }

    #[test]
    fn a_hidden_process_counts_only_when_everything_says_the_turn_left_it() {
        let since = UNIX_EPOCH + Duration::from_secs(50);
        let left = proc(20, 10, "sleep 300", None);
        assert_eq!(pick(std::slice::from_ref(&left), "t", since, true), [LeftGroup { pgid: 10, command: "sleep 300".into() }]);
        let before = Proc { started: Some(UNIX_EPOCH + Duration::from_secs(10)), ..left.clone() };
        let parented = Proc { orphan: false, ..left.clone() };
        let leader = Proc { pid: 10, ..left.clone() };
        let unknown_start = Proc { started: None, ..left.clone() };
        let led = vec![left.clone(), proc(10, 10, "zsh", Some(&[]))];
        for (why, procs) in [("started before the turn", vec![before]), ("still has a parent", vec![parented]), ("leads its own group", vec![leader]), ("its group's leader lives", led), ("start unknown", vec![unknown_start])] {
            assert!(pick(&procs, "t", since, true).is_empty(), "{why}");
        }
        assert!(pick(std::slice::from_ref(&left), "t", since, false).is_empty(), "only when the turn backgrounded something");
        let readable = Proc { env: Some(vec!["HOME=/h".into()]), ..left };
        assert!(pick(&[readable], "t", since, true).is_empty(), "a readable environment without the mark is someone else's");
    }

    #[test]
    fn procargs2_splits_arguments_from_environment() {
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend_from_slice(b"/bin/sleep\0\0\0\0sleep\x00300\0HOME=/h\0KAEL_TURN=x\0\0junk");
        let (args, env) = parse_procargs2(&buf).unwrap();
        assert_eq!(args, ["sleep", "300"]);
        assert_eq!(env, ["HOME=/h", "KAEL_TURN=x"]);
    }

    #[test]
    fn long_commands_are_cut() {
        let long = "x".repeat(500);
        let text = command_text(&["sh".into(), long]);
        assert_eq!(text.chars().count(), COMMAND_CHARS);
        assert!(text.ends_with('…'));
        assert_eq!(command_text(&["sleep".into(), "30".into()]), "sleep 30");
    }

    /// A marked job in its own process group is found, and is gone from the list once it exits.
    /// The job is this test binary running [`sleeper`]: the system's own programs hide their
    /// environment on macOS, this one does not.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_marked_process_in_its_own_group_is_found_until_it_exits() {
        use std::os::unix::process::CommandExt;
        let mark = new_mark();
        let since = SystemTime::now() - Duration::from_secs(5);
        let mut job = std::process::Command::new(std::env::current_exe().unwrap());
        job.args(["--exact", "infrastructure::process::left_running::tests::sleeper", "--ignored"]).env(MARK_VAR, &mark).stdout(std::process::Stdio::null()).process_group(0);
        let mut job = job.spawn().unwrap();
        let pid = job.id();
        let mut found = None;
        for _ in 0..50 {
            found = left_groups(&mark, since, false).into_iter().find(|g| g.pgid == pid);
            if found.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = job.kill();
        job.wait().unwrap();
        let found = found.expect("the marked job is found");
        assert!(found.command.contains("sleeper"), "{found:?}");
        assert!(left_groups(&mark, since, false).iter().all(|g| g.pgid != pid), "gone once it exited");
    }

    /// The job [`a_marked_process_in_its_own_group_is_found_until_it_exits`] runs.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "only run as the job of another test"]
    fn sleeper() {
        if std::env::var_os("SLEEPER_OWN_GROUP").is_some() {
            // SAFETY: moving this test process into a group of its own, as a detached job is.
            unsafe { libc::setpgid(0, 0) };
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}
