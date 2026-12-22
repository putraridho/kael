//! Turnout: jev-code in a desktop window. Sessions, the engine and its settings are jev-code's
//! own, so the terminal and this window share them.

mod answers;
mod attachments;
mod card_body;
mod card_keys;
mod changes;
mod commands;
mod composer;
mod conversation;
mod cull;
mod details;
mod drafts;
mod elsewhere;
mod file_facts;
mod focus;
mod floating;
mod follow;
mod icon;
mod input;
mod mark;
mod motion;
mod page;
mod prose;
mod reading;
mod reasoning;
mod redraw;
mod selection;
mod session_menu;
mod sessions;
mod settings;
mod status;
mod steer_draw;
mod steer_label;
mod steer_menu;
mod switches;
mod text_check;
mod theme;
mod tooltip;
mod ui;
mod web_image;
mod welcome;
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

fn folder() -> String {
    std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".into())
}

fn main() {
    let started = std::time::Instant::now();
    // An agent may start this program as its question tool's server; that run ends here.
    turnout_core::infrastructure::engine::serve_question_tool_if_asked();
    if std::env::args().nth(1).as_deref() == Some("--check-text") {
        text_check::run_and_exit();
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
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
    let folder = folder();
    gpui_platform::application()
        .with_assets(icon::Assets)
        .run(move |cx: &mut App| {
            if let Err(e) = cx
                .text_system()
                .add_fonts(FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())
            {
                eprintln!("Turnout couldn't load its fonts: {e}");
            }
            cx.set_global(settings::load());
            input::bind_keys(cx);
            window::bind_keys(cx);
            focus::bind_keys(cx);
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
            let width = if scene.as_deref() == Some("narrow") {
                1000.0
            } else {
                1280.0
            };
            #[cfg(not(feature = "demo"))]
            let width = 1280.0;
            let bounds = Bounds::centered(None, size(px(width), px(820.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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
                let (_keep, updates) = tokio::sync::mpsc::unbounded_channel();
                cx.open_window(options, move |window, cx| {
                    let ws = cx.new(|cx| {
                        window::Workspace::new(
                            folder,
                            Box::new(demo::Quiet),
                            updates,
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
            let (host, updates) =
                turnout_core::infrastructure::engine::EngineHost::start(&handle, true);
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
                    window::Workspace::new(folder, Box::new(host), updates, history, window, cx)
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
    drop(runtime);
}
