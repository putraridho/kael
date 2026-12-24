//! Type-ahead tests: a chunk through the console.

use super::*;

#[test]
fn a_chunk_through_the_console_queues_and_reports_esc() {
    use kael_testkit::capture::Buf;
    use crate::console::terminal_ui::ConsoleConfig;
    let console = Console::new(
        Box::new(Buf::default()),
        Box::new(Buf::default()),
        ConsoleConfig { out_style: crate::render::Style::off(), err_style: crate::render::Style::off(), width: 80, live: false, project: "/tmp".into(), stream_answers: true },
    );
    let mut d = Draft::default();
    assert!(!handle_chunk(&console, &mut d, b"first\r"));
    assert!(!handle_chunk(&console, &mut d, b"urgent"));
    assert!(handle_chunk(&console, &mut d, b"\x1b"));
    assert_eq!(console.take_queued(), Some("urgent".to_string()), "a message sent with Esc goes first");
    assert_eq!(console.take_queued(), Some("first".to_string()));
    assert_eq!(console.take_queued(), None);
}

fn live_console(err: kael_testkit::capture::Buf) -> Console {
    use kael_testkit::capture::Buf;
    use crate::console::terminal_ui::ConsoleConfig;
    let console = Console::new(
        Box::new(Buf::default()),
        Box::new(err),
        ConsoleConfig { out_style: crate::render::Style::off(), err_style: crate::render::Style::off(), width: 80, live: true, project: "/tmp".into(), stream_answers: true },
    )
    .with_type_ahead();
    console.begin_turn();
    console
}

/// The chunks a terminal hands the reader for a paste: at most 1 KiB each.
fn paste_chunks(bytes: usize) -> Vec<Vec<u8>> {
    let line = "let value = compute(input, 42); // a pasted line of code\n";
    let paste: Vec<u8> = line.repeat(bytes / line.len() + 1).into_bytes()[..bytes].to_vec();
    paste.chunks(1024).map(<[u8]>::to_vec).collect()
}

#[test]
fn a_pasted_chunk_redraws_the_field_once_and_ends_on_the_same_frame() {
    use kael_testkit::capture::Buf;
    let err = Buf::default();
    let console = live_console(err.clone());
    let mut d = Draft::default();
    for chunk in paste_chunks(3000) {
        handle_chunk(&console, &mut d, &chunk);
    }
    let written = String::from_utf8_lossy(&err.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)).into_owned();
    let redraws = written.matches("\r\n\x1b[2K").count();
    assert_eq!(redraws, 4, "the turn's first draw, then one per chunk: {written:?}");
    assert!(written.ends_with("› …e(input, 42); // a pasted line of code⏎let value = compute(input, 42); // a▏"), "the last frame shows the draft as the paste left it: {written:?}");
    assert_eq!(d.text.len(), 3000);
}

/// `cargo test --release -p kael-tui typeahead_paste_timing -- --ignored --nocapture`
#[test]
#[ignore]
fn typeahead_paste_timing() {
    let chunks = paste_chunks(1 << 20);
    let mut best = std::time::Duration::MAX;
    for _ in 0..3 {
        let console = live_console(kael_testkit::capture::Buf::default());
        let mut d = Draft::default();
        let t = std::time::Instant::now();
        for chunk in &chunks {
            handle_chunk(&console, &mut d, chunk);
        }
        best = best.min(t.elapsed());
    }
    println!("1 MiB paste through type-ahead: {best:?}");
}
