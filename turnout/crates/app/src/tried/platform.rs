//! A computer with no screen for the window's tests: it opens the real [`Workspace`], lays it
//! out, and takes presses and keys, all on the test's own thread and by a clock the test moves.
//! GPUI's own test platform would do the same, but its `test-support` feature needs packages
//! this workspace doesn't have.
//!
//! [`Workspace`]: crate::window::Workspace

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    px, size, Action, ActivityGuard, AnyWindowHandle, BackgroundExecutor, Bounds, Capslock,
    ClipboardItem, CursorStyle, DispatchEventResult, DummyKeyboardMapper, ForegroundExecutor,
    GpuSpecs, HeadlessAtlas, Keymap, Menu, MenuItem, Modifiers, NoopTextSystem, OperatingSystem,
    PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay,
    PlatformInfo, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, PlatformWindow, Point, Priority,
    PromptButton, PromptLevel, RequestFrameOptions, Result, RunnableVariant, Scene, Size, Task,
    ThermalState, WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowParams, WindowVisibility,
};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

/// The window's size.
pub(super) const WIDE: f32 = 1280.0;
pub(super) const TALL: f32 = 820.0;

/// Runs what the app spawns: what is for the UI thread when [`Self::run`] is called, what is for
/// another thread at once, and a timer when the clock is moved past it.
#[derive(Default)]
pub(super) struct Dispatcher(Mutex<Due>);

#[derive(Default)]
struct Due {
    main: VecDeque<RunnableVariant>,
    timers: Vec<(Duration, RunnableVariant)>,
    /// Cmd-K's looks into the store, while that takes its time.
    stalled: Option<Vec<RunnableVariant>>,
    now: Duration,
}

impl Dispatcher {
    fn due<R>(&self, f: impl FnOnce(&mut Due) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Runs what waits for the UI thread, and what that asks for, until nothing does.
    pub(super) fn run(&self) {
        while let Some(next) = self.due(|d| d.main.pop_front()) {
            next.run();
        }
    }

    /// Has the store take its time over what Cmd-K looks for, or answer.
    pub(super) fn stalls(&self, on: bool) {
        let kept = self.due(|d| std::mem::replace(&mut d.stalled, on.then(Vec::new)));
        for next in kept.unwrap_or_default() {
            next.run();
        }
    }

    /// Moves the clock on by `by`, stopping at each timer on the way.
    pub(super) fn wait(&self, by: Duration) {
        let end = self.due(|d| d.now) + by;
        loop {
            self.run();
            let next = self.due(|d| {
                let at = (0..d.timers.len()).min_by_key(|i| d.timers[*i].0)?;
                if d.timers[at].0 > end {
                    return None;
                }
                let (due, timer) = d.timers.remove(at);
                d.now = d.now.max(due);
                Some(timer)
            });
            match next {
                Some(timer) => {
                    timer.run();
                }
                None => break,
            }
        }
        self.due(|d| d.now = end);
    }
}

impl PlatformDispatcher for Dispatcher {
    fn is_main_thread(&self) -> bool {
        true
    }

    fn dispatch(&self, runnable: RunnableVariant, _: Priority) {
        let looks = runnable.metadata().location.file().ends_with("palette/looks.rs");
        let now = self.due(|d| match &mut d.stalled {
            Some(kept) if looks => {
                kept.push(runnable);
                None
            }
            _ => Some(runnable),
        });
        if let Some(runnable) = now {
            runnable.run();
        }
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _: Priority) {
        self.due(|d| d.main.push_back(runnable));
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        self.due(|d| d.timers.push((d.now + duration, runnable)));
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        std::thread::spawn(f);
    }
}

type OnFrame = Box<dyn FnMut(RequestFrameOptions)>;
type OnInput = Box<dyn FnMut(PlatformInput) -> DispatchEventResult>;
type OnResize = Box<dyn FnMut(Size<Pixels>, f32)>;

/// What the one window has asked to be told of.
#[derive(Default)]
struct Asked {
    frame: Option<OnFrame>,
    input: Option<OnInput>,
    typing: Option<PlatformInputHandler>,
    resize: Option<OnResize>,
    /// How wide and how high it was made since it was opened.
    wide: Option<f32>,
    should_close: Option<Box<dyn FnMut() -> bool>>,
    /// Whether the program was told to quit.
    quit: bool,
    tall: Option<f32>,
}

/// The window, as the system would hold it.
#[derive(Clone, Default)]
pub(super) struct Screen(Rc<RefCell<Asked>>);

impl Screen {
    /// Has the window draw, if it has anything to.
    pub(super) fn frame(&self) {
        let taken = self.0.borrow_mut().frame.take();
        if let Some(mut frame) = taken {
            frame(RequestFrameOptions::default());
            self.0.borrow_mut().frame.get_or_insert(frame);
        }
    }

    /// Gives the window `input`. Whether nothing in it took that.
    pub(super) fn input(&self, input: PlatformInput) -> bool {
        let taken = self.0.borrow_mut().input.take();
        let Some(mut on_input) = taken else {
            return true;
        };
        let result = on_input(input);
        self.0.borrow_mut().input.get_or_insert(on_input);
        result.propagate
    }

    /// Presses the window's own close button. Whether that closes it at once.
    pub(super) fn closes(&self) -> bool {
        let taken = self.0.borrow_mut().should_close.take();
        let Some(mut asks) = taken else {
            return true;
        };
        let closes = asks();
        self.0.borrow_mut().should_close.get_or_insert(asks);
        closes
    }

    /// Whether the program was told to quit since the last call.
    pub(super) fn quits(&self) -> bool {
        std::mem::take(&mut self.0.borrow_mut().quit)
    }

    /// Makes the window `wide`.
    pub(super) fn widen(&self, wide: f32) {
        self.resizes(wide, TALL);
    }

    /// Makes the window `wide` by `tall`.
    pub(super) fn resizes(&self, wide: f32, tall: f32) {
        self.0.borrow_mut().wide = Some(wide);
        self.0.borrow_mut().tall = Some(tall);
        let taken = self.0.borrow_mut().resize.take();
        if let Some(mut resize) = taken {
            resize(size(px(wide), px(tall)), 1.0);
            self.0.borrow_mut().resize.get_or_insert(resize);
        }
    }

    /// Types `text` into the field that has the keyboard, if one does.
    pub(super) fn typed(&self, text: &str) {
        let taken = self.0.borrow_mut().typing.take();
        if let Some(mut typing) = taken {
            typing.replace_text_in_range(None, text);
            self.0.borrow_mut().typing.get_or_insert(typing);
        }
    }
}

impl HasWindowHandle for Screen {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl HasDisplayHandle for Screen {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl PlatformWindow for Screen {
    fn bounds(&self) -> Bounds<Pixels> {
        let wide = self.0.borrow().wide.unwrap_or(WIDE);
        let tall = self.0.borrow().tall.unwrap_or(TALL);
        Bounds::new(Point::default(), size(px(wide), px(tall)))
    }
    fn is_maximized(&self) -> bool {
        false
    }
    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds())
    }
    fn content_size(&self) -> Size<Pixels> {
        self.bounds().size
    }
    fn resize(&mut self, _: Size<Pixels>) {}
    fn scale_factor(&self) -> f32 {
        1.0
    }
    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }
    fn mouse_position(&self) -> Point<Pixels> {
        Point::default()
    }
    fn modifiers(&self) -> Modifiers {
        Modifiers::default()
    }
    fn capslock(&self) -> Capslock {
        Capslock::default()
    }
    fn set_input_handler(&mut self, typing: PlatformInputHandler) {
        self.0.borrow_mut().typing = Some(typing);
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.borrow_mut().typing.take()
    }
    fn prompt(
        &self,
        _: PromptLevel,
        _: &str,
        _: Option<&str>,
        _: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        None
    }
    fn activate(&self) {}
    fn is_active(&self) -> bool {
        true
    }
    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }
    fn is_hovered(&self) -> bool {
        true
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Opaque
    }
    fn set_title(&mut self, _: &str) {}
    fn set_background_appearance(&self, _: WindowBackgroundAppearance) {}
    fn minimize(&self) {}
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {}
    fn is_fullscreen(&self) -> bool {
        false
    }
    fn on_request_frame(&self, callback: OnFrame) {
        self.0.borrow_mut().frame = Some(callback);
    }
    fn on_input(&self, callback: OnInput) {
        self.0.borrow_mut().input = Some(callback);
    }
    fn on_active_status_change(&self, _: Box<dyn FnMut(bool)>) {}
    fn on_visibility_change(&self, _: Box<dyn FnMut(WindowVisibility)>) {}
    fn on_hover_status_change(&self, _: Box<dyn FnMut(bool)>) {}
    fn on_resize(&self, callback: OnResize) {
        self.0.borrow_mut().resize = Some(callback);
    }
    fn on_moved(&self, _: Box<dyn FnMut()>) {}
    fn on_display_changed(&self, _: Box<dyn FnMut()>) {}
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.borrow_mut().should_close = Some(callback);
    }
    fn on_hit_test_window_control(&self, _: Box<dyn FnMut() -> Option<WindowControlArea>>) {}
    fn on_close(&self, _: Box<dyn FnOnce()>) {}
    fn on_appearance_changed(&self, _: Box<dyn FnMut()>) {}
    fn draw(&self, _: &Scene) {}
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        Arc::new(HeadlessAtlas::default())
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }
    fn update_ime_position(&self, _: Bounds<Pixels>) {}
}

struct Layout;

impl PlatformKeyboardLayout for Layout {
    fn id(&self) -> &str {
        "tried"
    }
    fn name(&self) -> &str {
        "Tried"
    }
}

/// The computer: one window, a clipboard, no dialogs.
pub(super) struct Computer {
    background: BackgroundExecutor,
    foreground: ForegroundExecutor,
    screen: Screen,
    clipboard: RefCell<Option<ClipboardItem>>,
}

impl Computer {
    pub(super) fn new(dispatcher: Arc<Dispatcher>, screen: Screen) -> Self {
        Self {
            background: BackgroundExecutor::new(dispatcher.clone()),
            foreground: ForegroundExecutor::new(dispatcher),
            screen,
            clipboard: RefCell::default(),
        }
    }
}

impl Platform for Computer {
    fn platform_info(&self) -> PlatformInfo {
        PlatformInfo {
            os: OperatingSystem::Linux,
            target: PlatformTarget::Native,
        }
    }
    fn background_executor(&self) -> BackgroundExecutor {
        self.background.clone()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground.clone()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        Arc::new(NoopTextSystem::new())
    }
    fn run(&self, on_finish_launching: Box<dyn FnOnce()>) {
        on_finish_launching();
    }
    fn quit(&self) {
        self.screen.0.borrow_mut().quit = true;
    }
    fn restart(&self, _: Option<PathBuf>, _: Vec<OsString>) {}
    fn activate(&self, _: bool) {}
    fn hide(&self) {}
    fn hide_other_apps(&self) {}
    fn unhide_other_apps(&self) {}
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        Vec::new()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }
    fn on_displays_changed(&self, _: Box<dyn FnMut()>) {}
    fn active_window(&self) -> Option<AnyWindowHandle> {
        None
    }
    fn open_window(&self, _: AnyWindowHandle, _: WindowParams) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(self.screen.clone()))
    }
    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }
    fn open_url(&self, _: &str) {}
    fn on_open_urls(&self, _: Box<dyn FnMut(Vec<String>)>) {}
    fn register_url_scheme(&self, _: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn prompt_for_paths(
        &self,
        _: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        oneshot::channel().1
    }
    fn prompt_for_new_path(
        &self,
        _: &Path,
        _: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        oneshot::channel().1
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        false
    }
    fn reveal_path(&self, _: &Path) {}
    fn open_with_system(&self, _: &Path) {}
    fn on_quit(&self, _: Box<dyn FnMut() -> bool>) {}
    fn on_reopen(&self, _: Box<dyn FnMut()>) {}
    fn on_system_sleep(&self, _: Box<dyn FnMut()>) {}
    fn on_system_wake(&self, _: Box<dyn FnMut()>) {}
    fn set_menus(&self, _: Vec<Menu>, _: &Keymap) {}
    fn set_dock_menu(&self, _: Vec<MenuItem>, _: &Keymap) {}
    fn on_app_menu_action(&self, _: Box<dyn FnMut(&dyn Action)>) {}
    fn on_will_open_app_menu(&self, _: Box<dyn FnMut()>) {}
    fn on_validate_app_menu_command(&self, _: Box<dyn FnMut(&dyn Action) -> bool>) {}
    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }
    fn on_thermal_state_change(&self, _: Box<dyn FnMut()>) {}
    fn prevent_idle_sleep(&self, _: &str) -> Task<Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }
    fn app_path(&self) -> Result<PathBuf> {
        Ok(std::env::current_exe()?)
    }
    fn path_for_auxiliary_executable(&self, _: &str) -> Result<PathBuf> {
        Ok(std::env::current_exe()?)
    }
    fn set_cursor_style(&self, _: CursorStyle) {}
    fn hide_cursor_until_mouse_moves(&self) {}
    fn is_cursor_visible(&self) -> bool {
        true
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        false
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.clipboard.borrow().clone()
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        *self.clipboard.borrow_mut() = Some(item);
    }
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        None
    }
    fn write_to_primary(&self, _: ClipboardItem) {}
    fn write_credentials(&self, _: &str, _: &str, _: &[u8]) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn read_credentials(&self, _: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }
    fn delete_credentials(&self, _: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(Layout)
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }
    fn on_keyboard_layout_change(&self, _: Box<dyn FnMut()>) {}
}
