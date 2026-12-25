//! Turnout: jev-code in a desktop window. Sessions, the engine and its settings are jev-code's
//! own, so the terminal and this window share them.
// `tried` runs on Linux alone, so in the tests of other systems what only it uses is unused.
#![cfg_attr(all(test, not(target_os = "linux")), allow(dead_code))]

mod ais;
mod answers;
mod attachments;
mod card_body;
mod card_keys;
mod changes;
mod chats;
mod choices;
mod closing;
mod code_face;
mod commands;
mod composer;
mod conversation;
mod details;
mod draft_file;
mod drafts;
mod elsewhere;
mod file_facts;
mod focus;
mod floating;
mod follow;
mod forks;
mod icon;
mod input;
mod left_as;
mod mark;
mod motion;
mod page;
mod palette;
mod panel;
mod plan_panel;
mod prose;
mod reading;
mod reasoning;
mod redraw;
mod selection;
mod session_menu;
mod sessions;
mod settings;
mod shortcuts;
mod slash;
mod status;
mod steer_draw;
mod steer_label;
mod steer_menu;
mod switches;
mod text_check;
mod theme;
mod tooltip;
mod transcript;
mod ui;
mod web_image;
mod welcome;
#[cfg(all(test, target_os = "linux"))]
mod tried;
mod when;
mod window;
mod workers;

#[cfg(feature = "demo")]
mod demo;

use std::borrow::Cow;

use gpui::{px, size, App, AppContext, Bounds, WindowBounds, WindowOptions};

/// A key binding with the platform's command key: `secondary!("n")` is `cmd-n` on macOS and
/// `ctrl-n` elsewhere.
#[macro_export]
macro_rules! secondary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

const FONTS: [&[u8]; 4] = [
    include_bytes!("../../../assets/fonts/DMSans-Regular.ttf"),
    include_bytes!("../../../assets/fonts/DMSans-Medium.ttf"),
    include_bytes!("../../../assets/fonts/DMMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/InstrumentSerif-Regular.ttf"),
];

/// The bundled faces, and the code face at the sizes it has inside a sentence.
fn fonts() -> Vec<Cow<'static, [u8]>> {
    let bundled = FONTS.iter().map(|b| Cow::Borrowed(*b));
    bundled.chain(code_face::all()).collect()
}

fn folder() -> String {
    use std::io::IsTerminal;
    let here = || {
        let last = left_as::load().folder.map(std::path::PathBuf::from);
        let typed = std::io::stdin().is_terminal();
        let here = std::env::current_dir().ok().map(|here| here.canonicalize().unwrap_or(here));
        left_as::starts_in(here, left_as::home().as_deref(), typed, last)
    };
    std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .or_else(here)
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".into())
}

/// Quits the ordinary way, which ends every running turn and command first, when the system
/// tells the program to end (logging out, `kill`).
#[cfg(unix)]
fn quit_when_told(runtime: &tokio::runtime::Handle, cx: &mut App) {
    use tokio::signal::unix::{signal, SignalKind};
    let (tell, told) = tokio::sync::oneshot::channel();
    runtime.spawn(async move {
        if let Ok(mut ended) = signal(SignalKind::terminate()) {
            ended.recv().await;
            let _ = tell.send(());
        }
    });
    cx.spawn(async move |cx| {
        if told.await.is_ok() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

#[cfg(not(unix))]
fn quit_when_told(_: &tokio::runtime::Handle, _: &mut App) {}

/// How large the window opens, and whether it fills the screen: as it was left.
fn how_left(cx: &App) -> (gpui::Size<gpui::Pixels>, bool) {
    left_as::load().window(cx.primary_display().map(|d| d.bounds().size))
}

fn main() {
    let started = std::time::Instant::now();
    // An agent may start this program as its question tool's server; that run ends here.
    turnout_core::infrastructure::engine::serve_question_tool_if_asked();
    turnout_core::infrastructure::engine::serve_plan_tool_if_asked();
    if std::env::args().nth(1).as_deref() == Some("--check-text") {
        text_check::run_and_exit();
    }
    let folder = folder();
    turnout_core::infrastructure::engine::read_settings_files(std::path::Path::new(&folder));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .thread_name("turnout-engine")
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Turnout couldn't start its engine: {e}");
            std::process::exit(1);
        }
    };
    let handle = runtime.handle().clone();
    gpui_platform::application()
        .with_assets(icon::Assets)
        .run(move |cx: &mut App| {
            if let Err(e) = cx
                .text_system()
                .add_fonts(fonts())
            {
                eprintln!("Turnout couldn't load its fonts: {e}");
            }
            cx.set_global(settings::load());
            shortcuts::bind_all(cx);
            #[cfg(feature = "demo")]
            let scene = demo::scene();
            #[cfg(feature = "demo")]
            match scene.as_deref() {
                Some("large") => cx.set_global(theme::Type {
                    size: theme::TextSize::Large,
                    ..theme::Type::default()
                }),
                Some("small") => cx.set_global(theme::Type {
                    size: theme::TextSize::Small,
                    ..theme::Type::default()
                }),
                _ => {}
            }
            #[cfg(feature = "demo")]
            if std::env::var_os("TURNOUT_DEMO_LIGHT").is_some() {
                cx.set_global(theme::Type {
                    theme: theme::Theme::Light,
                    ..settings::load()
                });
            }
            #[cfg(feature = "demo")]
            let left = match scene.as_deref() {
                Some("narrow") => (size(px(1000.0), px(820.0)), false),
                Some(_) => (size(px(1280.0), px(820.0)), false),
                None => how_left(cx),
            };
            #[cfg(not(feature = "demo"))]
            let left = how_left(cx);
            let bounds = Bounds::centered(None, left.0, cx);
            let options = WindowOptions {
                window_bounds: Some(match left.1 {
                    true => WindowBounds::Maximized(bounds),
                    false => WindowBounds::Windowed(bounds),
                }),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Turnout".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(window::LEAST.0), px(window::LEAST.1))),
                app_id: Some("turnout".into()),
                ..Default::default()
            };
            #[cfg(feature = "demo")]
            if let Some(scene) = scene {
                cx.open_window(options, move |window, cx| {
                    let ws = cx.new(|cx| {
                        window::Workspace::new(
                            folder,
                            demo::quiet(),
                            std::sync::Arc::new(demo::Saved),
                            window,
                            cx,
                        )
                    });
                    ws.update(cx, |ws, cx| demo::play(ws, &scene, cx));
                    demo::press_keys(window, cx);
                    ws
                })
                .detach();
                cx.activate(true);
                return;
            }
            quit_when_told(&handle, cx);
            let choices = turnout_core::infrastructure::engine::Choices::default();
            let start: chats::StartEngine = std::rc::Rc::new(move || {
                let (host, updates) =
                    turnout_core::infrastructure::engine::EngineHost::start(&handle, true, &choices);
                (Box::new(host), updates)
            });
            let history = std::sync::Arc::new(turnout_core::infrastructure::history::SavedSessions);
            cx.open_window(options, move |window, cx| {
                // The smoke test reads this line to time the start (packaging/smoke.sh).
                if std::env::var_os("TURNOUT_TIMING").is_some() {
                    window.on_next_frame(move |_, _| {
                        eprintln!(
                            "turnout: window ready in {} ms",
                            started.elapsed().as_millis()
                        );
                    });
                }
                cx.new(|cx| {
                    window::Workspace::new(folder, start, history, window, cx)
                })
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
    // Every turn was told to stop. What still runs here is let go; its processes end with it.
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
}
