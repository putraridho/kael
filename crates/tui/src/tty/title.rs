//! Look away from a long turn: the terminal's title bar says what the agent is doing. The
//! bell rings when a long turn ends (see `repl::session::turn`) and when something new waits
//! on you (see `app::frontend_loop::signal`). The same activity is also reported as OSC 7501
//! (the Program Status Protocol), so a terminal multiplexer can list the running agent.

/// What the agent is doing, as the title bar says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Running,
    /// Waiting for an approval or an answer.
    Waiting,
    Done,
    Failed,
}

/// Why a blocked agent waits on the person, as OSC 7501 says it: `permission` for a tool that
/// wants a yes (the planner's approval card, a worker's question), `question` for a yes or no,
/// a question or a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Permission,
    Question,
}

impl Blocked {
    fn value(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
        }
    }
}

impl Activity {
    fn mark(self) -> &'static str {
        match self {
            Self::Idle => "○",
            Self::Running => "●",
            Self::Waiting => "?",
            Self::Done => "✓",
            Self::Failed => "✗",
        }
    }
}

/// The OSC sequence that sets the tab title: the activity mark and the thread's name
/// (`● Parser fix`), or `● Kael` when it has none. Control characters in the name are
/// dropped so a name can never end the sequence.
pub fn title_sequence(activity: Activity, session: &str) -> String {
    let name = session_name(session);
    format!("\x1b]0;{} {name}\x07", activity.mark())
}

/// The session's name as the title shows it: control characters dropped, trimmed, `Kael`
/// when nothing is left.
fn session_name(session: &str) -> String {
    let name: String = session.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if name.is_empty() { "Kael" } else { name }.to_string()
}

/// The longest name OSC 7501 carries: the protocol caps the decoded title at this many bytes.
const STATUS_TITLE_MAX: usize = 192;
/// The agent's name in the status report.
const APP: &str = "kael";

/// The OSC 7501 status report (`ESC ] 7501 ; key=value … ESC \`) for `activity`: terminals
/// and multiplexers that know the protocol list the running agent and its state. Each report
/// replaces the last one whole, so `app` and `title` go out every time; `blocked` says why the
/// agent waits, and is left out when it does not wait. The title is the session's name as the
/// window title writes it, base64 so no byte of it can end the sequence early or carry a
/// control character, and cut to whole characters so the cut never splits one.
pub fn status_sequence(activity: Activity, blocked: Option<Blocked>, session: &str) -> String {
    let state = match activity {
        Activity::Idle => "idle",
        Activity::Running => "working",
        Activity::Waiting => "blocked",
        Activity::Done => "done",
        Activity::Failed => "error",
    };
    let mut pairs = format!("state={state}:app={APP}");
    // The protocol reads `kind` only with `blocked`, so it never goes out with another state.
    if let Some(blocked) = blocked.filter(|_| activity == Activity::Waiting) {
        pairs.push_str(&format!(":kind={}", blocked.value()));
    }
    let name = session_name(session);
    let end = STATUS_TITLE_MAX.min(name.len());
    let end = (0..=end).rev().find(|&e| name.is_char_boundary(e)).unwrap_or_default();
    pairs.push_str(&format!(":title={}", kael_shared::domain::base64::encode(&name.as_bytes()[..end])));
    format!("\x1b]7501;{pairs}\x1b\\")
}

/// The OSC 7501 report that removes the record: the agent is gone.
pub fn status_clear() -> String {
    format!("\x1b]7501;state=clear:app={APP}\x1b\\")
}

/// Whether a `JEV_BELL` value turns the bell off (`off`, `0`, `false`, `no`, any case).
pub fn bell_off(setting: Option<&str>) -> bool {
    setting.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_says_what_is_happening() {
        assert_eq!(title_sequence(Activity::Running, "parser fix"), "\x1b]0;● parser fix\x07");
        assert_eq!(title_sequence(Activity::Done, ""), "\x1b]0;✓ Kael\x07");
        assert_eq!(title_sequence(Activity::Waiting, "x"), "\x1b]0;? x\x07");
    }

    #[test]
    fn a_session_name_cannot_inject_escapes() {
        let t = title_sequence(Activity::Idle, "a\x07\x1b]0;evil\x07b");
        assert_eq!(t.matches('\x07').count(), 1, "only the terminator: {t:?}");
        assert_eq!(t.matches('\x1b').count(), 1);
    }

    /// Test-only base64 decode, to read back what [`status_sequence`] encoded.
    fn decode64(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut acc = 0u32;
        let mut bits = 0u32;
        for c in text.chars() {
            if c == '=' {
                break;
            }
            let v = match c {
                'A'..='Z' => u32::from(c) - u32::from('A'),
                'a'..='z' => u32::from(c) - u32::from('a') + 26,
                '0'..='9' => u32::from(c) - u32::from('0') + 52,
                '+' => 62,
                '/' => 63,
                _ => panic!("not base64: {c}"),
            };
            acc = (acc << 6) | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
        }
        out
    }

    /// The part of a status report the protocol reads: between the introducer and the
    /// terminator.
    fn status_payload(sequence: &str) -> &str {
        sequence.strip_prefix("\x1b]7501;").expect("introducer").strip_suffix("\x1b\\").expect("terminator")
    }

    #[test]
    fn the_status_says_what_is_happening_in_each_state() {
        let title = kael_shared::domain::base64::encode(b"parser fix");
        assert_eq!(status_sequence(Activity::Idle, None, ""), "\x1b]7501;state=idle:app=kael:title=S2FlbA==\x1b\\");
        assert_eq!(status_sequence(Activity::Running, None, "parser fix"), format!("\x1b]7501;state=working:app=kael:title={title}\x1b\\"));
        assert_eq!(status_sequence(Activity::Done, None, ""), "\x1b]7501;state=done:app=kael:title=S2FlbA==\x1b\\");
        assert_eq!(status_sequence(Activity::Failed, None, ""), "\x1b]7501;state=error:app=kael:title=S2FlbA==\x1b\\");
    }

    #[test]
    fn the_kind_is_reported_only_while_blocked() {
        let blocked = status_sequence(Activity::Waiting, Some(Blocked::Permission), "x");
        assert!(blocked.contains(":kind=permission:"), "{blocked:?}");
        assert_eq!(status_sequence(Activity::Waiting, Some(Blocked::Question), ""), "\x1b]7501;state=blocked:app=kael:kind=question:title=S2FlbA==\x1b\\");
        for activity in [Activity::Idle, Activity::Running, Activity::Done, Activity::Failed] {
            let s = status_sequence(activity, Some(Blocked::Permission), "");
            assert!(!s.contains("kind="), "{activity:?} carries no kind: {s:?}");
        }
    }

    #[test]
    fn the_status_title_is_the_session_name_encoded() {
        assert_eq!(decode64("S2FlbA=="), b"Kael");
        let s = status_sequence(Activity::Running, None, "parser fix");
        let title = status_payload(&s).split(":title=").nth(1).expect("title pair");
        assert_eq!(decode64(title), b"parser fix", "the title is base64 of the name");
    }

    #[test]
    fn a_hostile_session_name_cannot_inject_or_grow_the_status() {
        let name = format!("a\x07\x1b\\:;evil\n\t\u{00e9}{}", "x".repeat(1000));
        let s = status_sequence(Activity::Waiting, Some(Blocked::Permission), &name);
        assert_eq!(s.matches("\x1b]").count(), 1, "one introducer: {s:?}");
        assert_eq!(s.matches("\x1b\\").count(), 1, "one terminator: {s:?}");
        let payload = status_payload(&s);
        assert!(payload.chars().all(|c| c.is_ascii_alphanumeric() || "_.,+/=-:".contains(c)), "only value bytes and the `:` between pairs: {payload:?}");
        assert!(!payload.contains(';'), "no `;` past the one after 7501: {payload:?}");
        let title = payload.split(":title=").nth(1).expect("title pair");
        let decoded = decode64(title);
        assert!(decoded.len() <= 192, "the title is cut to the cap: {}", decoded.len());
        assert!(decoded.iter().all(|b| !b.is_ascii_control()), "no control byte survives: {decoded:?}");
        assert!(s.len() <= 4096, "the whole sequence fits: {}", s.len());
    }

    #[test]
    fn a_long_multibyte_name_is_cut_on_whole_characters() {
        let name = "\u{00e9}".repeat(200); // 400 bytes of two-byte characters
        let s = status_sequence(Activity::Running, None, &name);
        let title = status_payload(&s).split(":title=").nth(1).expect("title pair");
        let decoded = decode64(title);
        assert_eq!(decoded.len(), 192, "cut whole characters to the cap: {}", decoded.len());
        assert_eq!(String::from_utf8(decoded).expect("utf-8"), "\u{00e9}".repeat(96));
    }

    #[test]
    fn quitting_removes_the_status_record() {
        assert_eq!(status_clear(), "\x1b]7501;state=clear:app=kael\x1b\\");
    }

    #[test]
    fn bell_setting() {
        assert!(!bell_off(None) && !bell_off(Some("on")) && !bell_off(Some("1")));
        assert!(bell_off(Some("off")) && bell_off(Some(" No ")) && bell_off(Some("FALSE")) && bell_off(Some("0")));
    }
}
