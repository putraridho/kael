//! Command-line options and the auto-merge switch.

use std::path::PathBuf;

use crate::interface::mcp::compose::{parse_args, Args};
use kael_shared::ProviderId;
use crate::interface::mcp::lazy_delegator::auto_merge_on;

#[test]
fn auto_merge_is_on_unless_switched_off() {
    for on in [None, Some("1"), Some("on"), Some(""), Some("yes")] {
        assert!(auto_merge_on(on), "{on:?}");
    }
    for off in ["0", "off", "OFF", " false ", "no"] {
        assert!(!auto_merge_on(Some(off)), "{off}");
    }
}

#[test]
fn command_line_options() {
    let args = parse_args(["--dir".to_string(), "/repo".into(), "--planner".into(), "claude:claude-opus-5-5".into()]).unwrap();
    assert_eq!((args.dir, args.planner.as_str()), (Some(PathBuf::from("/repo")), "claude:claude-opus-5-5"));
    assert_eq!(parse_args([]).unwrap(), Args::default());
    assert!(parse_args(["--bogus".to_string()]).is_err());
    assert!(parse_args(["--dir".to_string()]).is_err());
    let avoid = parse_args(["--avoid".to_string(), "claude:claude-sonnet-5-5,antigravity:claude-opus-5-5-high".into()]).unwrap().avoid;
    assert!(avoid.contains(&(ProviderId::Claude, "claude-sonnet-5-5".into())) && avoid.contains(&(ProviderId::Gemini, "claude-opus-5-5-high".into())));
    assert_eq!(parse_args(["--worker".to_string(), "w3".into()]).unwrap().worker.as_deref(), Some("w3"));
    assert_eq!(parse_args(["--worker".to_string(), String::new()]).unwrap().worker, None);
    assert!(parse_args(["--worker".to_string()]).is_err());
    assert!(parse_args(["--avoid".to_string(), "claude".into()]).is_err());
    assert!(parse_args(["--avoid".to_string(), "nobody:x".into()]).is_err());
    assert_eq!(parse_args(["--conversation".to_string(), "1765500000000-4242".into()]).unwrap().conversation.as_deref(), Some("1765500000000-4242"));
    assert_eq!(parse_args(["--conversation".to_string(), String::new()]).unwrap().conversation, None, "an empty key is no key");
    assert!(parse_args(["--conversation".to_string()]).is_err());
}
