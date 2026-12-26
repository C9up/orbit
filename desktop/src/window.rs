//! The window: winit's loop on the process's main thread, the GPU surface,
//! the mouse. JS runs on another thread and only ever posts here.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use accesskit::{Action, ActionData, ActionRequest, TreeUpdate};
use orbit_host::{gesture, motion};
use serde_json::Value;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::color::palette::css::WHITE;
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture, PresentMode};
use vello::{kurbo, peniko};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, ResizeDirection, Window, WindowAttributes, WindowId, WindowLevel};

use crate::access;
use crate::field::{Clipboard, Command, Field, Pressed};
use crate::images::{Decoded, Key as ImageKey};
use crate::js;
use crate::keyboard;
use crate::memory;
use crate::menu::{Act, Menu};
use crate::menubar::{self, Bar};
use crate::modules::{Answer, Failure, Settle};
use crate::paint;
use crate::pasted;
use crate::picker::{self, Dialog};
use crate::place::{self, Monitor, Place};
use crate::pointer;
use crate::room::{Outcome, Room};
use crate::scene::{Kind, Reader, Scene, Sight};
use crate::selection::Unit;
use crate::spell;
use crate::splash::{self, Splash};
use crate::tray;
use crate::windows::{self, Asked, Deed};

/// How far one wheel notch scrolls, in dp (what Chromium does on Linux).
const NOTCH: f32 = 53.0;
/// What Page Down keeps of the page: a tenth of it.
const PAGE: f32 = 0.9;

/// Windows may put back what a new window showed first, the splash or nothing,
/// over the app's first images, and a still app would draw no more: it draws
/// for this long.
const SETTLING: Duration = Duration::from_millis(500);

/// Started without its window, how long the app has for its icon to show, until
/// the window opens all the same. The system's panel may start after the app.
const ICON_SHOWS: Duration = Duration::from_secs(20);

/// How long the caret shows, then hides.
const BLINK: Duration = Duration::from_millis(530);
/// Clicks closer than this, in time and in dp, make a double click.
const DOUBLE_CLICK: (Duration, f32) = (Duration::from_millis(400), 4.0);

/// What JS posts, applied in the order it came.
pub enum Post {
    Ops(Vec<u8>),
    Scroll {
        tag: i32,
        by: f32,
        to_end: bool,
    },
    ScrollTo {
        tag: i32,
        y: f32,
        smooth: bool,
    },
    /// An image a view waits for (images.rs).
    Image {
        key: ImageKey,
        image: Result<Decoded, String>,
    },
    /// A screen reader listens from now on, or what its user asks for in a
    /// window.
    Listened,
    Asked(i32, ActionRequest),
    /// The app heard a key: whether it leaves it to do what it does.
    KeyAnswer {
        id: i32,
        prevented: bool,
    },
    /// Give the keyboard to the element with this `id`, or to none.
    /// To what has this `id`, or the first thing inside; to nothing.
    Focus {
        id: Option<String>,
        inside: bool,
    },
    /// The mouse's shape over what is under it, or the usual one.
    Cursor(Option<CursorIcon>),
    /// Open or Save As (picker.rs).
    Dialog(Dialog),
    /// Another window (windows.rs), and what becomes of it. Closing the app's
    /// own is as if the user did.
    Open(Asked),
    Close(i32),
    Raise(i32),
    Title(i32, String),
    /// The size a window cannot go under, in dp.
    Least(i32, (f64, f64)),
    Do(i32, Deed),
    /// What is wrong in a field's text (spell.rs).
    Spelled(spell::Found),
    /// The app's menu bar, as menubar.rs reads it.
    MenuBar(Value),
    /// An item of a menu the system draws.
    Chosen(Act),
    /// The icon by the clock, or none.
    Tray(Option<tray::Look>),
    /// The app reads the clipboard, or writes this in it (clipboard.rs).
    Clipboard {
        write: Option<String>,
        settle: Settle,
    },
    Quit(i32),
}

/// What was typed, with the modifiers held then.
struct Typed {
    input: Input,
    modifiers: ModifiersState,
}

enum Input {
    Key(KeyEvent),
    Ime(Ime),
}

/// A key the app is hearing of, and may keep from doing what it does.
struct Heard {
    id: i32,
    event: KeyEvent,
    modifiers: ModifiersState,
    focus: Option<i32>,
}

/// How often to look where the mouse is while it drags files.
const DRAG_LOOK: Duration = Duration::from_millis(30);

/// How long `Post::Focus` waits for its element to show.
const FOCUS_WAIT: Duration = Duration::from_secs(1);

/// An event for JS (`OrbitHost.setEventHandler`).
pub struct Event {
    pub tag: i32,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub data: String,
}

static POSTS: Mutex<Vec<Post>> = Mutex::new(Vec::new());
static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static AWAKE: AtomicBool = AtomicBool::new(false);
/// JS set its event handler.
static LISTENING: AtomicBool = AtomicBool::new(false);
/// JS waits for a frame (`requestAnimationFrame`).
static JS_FRAME: AtomicBool = AtomicBool::new(false);
/// The viewport before JS could hear of it.
static MISSED_VIEWPORT: Mutex<Option<(f32, f32)>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn post(post: Post) {
    lock(&POSTS).push(post);
    wake();
}

/// Ask for a frame: something it reads changed. One wake-up per frame,
/// however many motion values a turn of JS sets.
pub fn wake() {
    if !AWAKE.swap(true, Ordering::AcqRel) {
        if let Some(proxy) = PROXY.get() {
            let _ = proxy.send_event(());
        }
    }
}

/// JS hears events from now on.
pub fn listen() {
    // Under the lock `viewport_changed` takes: no size falls in between.
    let mut missed = lock(&MISSED_VIEWPORT);
    LISTENING.store(true, Ordering::Release);
    if let Some((width, height)) = missed.take() {
        dispatch(viewport_event(width, height));
    }
}

/// Tell JS of the next frame, once.
pub fn request_js_frame() {
    JS_FRAME.store(true, Ordering::Release);
    wake();
}

fn viewport_changed(width: f32, height: f32) {
    let mut missed = lock(&MISSED_VIEWPORT);
    if LISTENING.load(Ordering::Acquire) {
        dispatch(viewport_event(width, height));
    } else {
        *missed = Some((width, height));
    }
}

fn viewport_event(width: f32, height: f32) -> Event {
    Event {
        tag: 0,
        kind: "topViewport".to_owned(),
        x: f64::from(width),
        y: f64::from(height),
        data: String::new(),
    }
}

fn dispatch(event: Event) {
    if LISTENING.load(Ordering::Acquire) {
        js::event(&event);
    }
}

pub struct Options {
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// Where the user left it.
    pub place: Option<Place>,
    /// Scroll for this many frames, then close and report (0: a normal run).
    pub bench_frames: usize,
    /// Present without waiting for the screen.
    pub uncapped: bool,
    /// Start in the icon by the clock, the window not open.
    pub hidden: bool,
    /// With the system's title bar and borders.
    pub frame: bool,
}

#[derive(Default)]
pub struct Report {
    /// `rssMb` and `pssMb` at the benchmark's end, the window still open: what
    /// the GPU's driver holds goes with it.
    pub memory: (Option<u64>, Option<u64>),
    pub code: i32,
    pub adapter: String,
    /// When the app's first views reached the screen.
    pub first_frame: Option<Instant>,
    /// Per benchmarked frame, in ms: since the previous one, and what the
    /// window's thread spent on it (waiting for the screen left out).
    pub intervals: Vec<f64>,
    pub busy: Vec<f64>,
}

/// What draws, for all the windows.
struct Gpu {
    context: RenderContext,
    /// On the device of the first window: a computer with two GPUs gives the
    /// others the same.
    renderer: Renderer,
    device: usize,
    room: Room,
}

/// A window on screen.
struct Screen {
    surface: RenderSurface<'static>,
    window: Arc<Window>,
    access: accesskit_winit::Adapter,
    /// The target's texture has never been drawn on: it is new, or resized.
    blank: bool,
}

/// A window nothing draws in yet.
struct Boot {
    window: Arc<Window>,
    access: accesskit_winit::Adapter,
    splash: Option<Splash>,
    /// Where the mouse and the keyboard went meanwhile.
    heard: Vec<WindowEvent>,
}

/// Files on the clipboard, or the pixels of an image.
enum Pasted {
    Files(Vec<PathBuf>),
    Image(arboard::ImageData<'static>),
}

/// The system's clipboard, opened when first used and kept: on Linux what was
/// copied is served by the process that copied it.
#[derive(Default)]
struct SystemClipboard {
    open: Option<arboard::Clipboard>,
    /// What a field was asked to paste and is the app's to take.
    pasted: Option<Pasted>,
}

impl SystemClipboard {
    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.open.is_none() {
            self.open = arboard::Clipboard::new()
                .map_err(|error| eprintln!("no clipboard: {error}"))
                .ok();
        }
        self.open.as_mut()
    }
}

impl SystemClipboard {
    /// What the app asked.
    fn answer(&mut self, write: Option<String>) -> Answer {
        let failure = |why: String| Failure::new("E_ORBIT_CLIPBOARD", why);
        let clipboard = self
            .open()
            .ok_or_else(|| failure("no clipboard".to_owned()))?;
        let answer = match write {
            Some(text) => clipboard.set_text(text).map(|()| Value::Null),
            None => match clipboard.get_text() {
                // Empty, or an image.
                Err(arboard::Error::ContentNotAvailable) => Ok(Value::String(String::new())),
                read => read.map(Value::String),
            },
        };
        answer.map_err(|error| failure(error.to_string()))
    }
}

impl Clipboard for SystemClipboard {
    fn read(&mut self) -> Option<String> {
        self.open()?.get_text().ok()
    }
    /// Files first: a file manager gives their paths as a text too. An image
    /// last, for a spreadsheet gives its cells as one.
    fn files(&mut self) -> bool {
        let Some(clipboard) = self.open() else {
            return false;
        };
        let paths = clipboard.get().file_list().unwrap_or_default();
        self.pasted = if paths.iter().any(|path| path.is_file()) {
            Some(Pasted::Files(paths))
        } else if clipboard.get_text().is_ok_and(|text| !text.is_empty()) {
            None
        } else {
            clipboard.get_image().ok().map(Pasted::Image)
        };
        self.pasted.is_some()
    }
    fn write(&mut self, text: String) {
        if let Some(Err(error)) = self.open().map(|clipboard| clipboard.set_text(text)) {
            eprintln!("copying failed: {error}");
        }
    }
}

/// X11 gives an IME a point alone, and its window opens right below: the
/// point is then the line's bottom.
#[cfg(target_os = "linux")]
fn below_the_point(event_loop: &ActiveEventLoop) -> bool {
    use winit::platform::x11::ActiveEventLoopExtX11;
    event_loop.is_x11()
}

#[cfg(not(target_os = "linux"))]
const fn below_the_point(_: &ActiveEventLoop) -> bool {
    false
}

/// How long a screen reader waits for what changes while the window moves.
const ACCESS_EVERY: Duration = Duration::from_millis(100);

/// accesskit calls these from the threads of its own, for a window.
#[derive(Clone, Copy)]
struct Access(i32);

impl accesskit::ActivationHandler for Access {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        post(Post::Listened);
        None
    }
}

impl accesskit::ActionHandler for Access {
    fn do_action(&mut self, request: ActionRequest) {
        post(Post::Asked(self.0, request));
    }
}

impl accesskit::DeactivationHandler for Access {
    fn deactivate_accessibility(&mut self) {}
}

/// A window, and what the user is doing in it.
struct Win {
    /// The app's number for it; 0 for its own.
    id: i32,
    title: String,
    /// None until it is open.
    screen: Option<Screen>,
    /// Where it is, and the name that is kept under, if it is.
    place: Option<Place>,
    remember: Option<String>,
    /// The size it cannot go under.
    least: (f64, f64),
    resizable: bool,
    /// It has the system's title bar and borders.
    frame: bool,
    on_top: bool,
    /// As JS knows it.
    maximized: bool,
    /// The last press on what moves the window.
    moved: Option<(Instant, (f32, f32))>,
    /// It is held there, or by this edge, and the mouse has not moved yet.
    holds: Option<((f32, f32), Option<ResizeDirection>)>,
    /// What the scene keeps of it while it looks at another.
    sight: Sight,
    cursor: (f32, f32),
    mouse_down: bool,
    pressed: Option<i32>,
    /// The field the mouse went down in: dragging selects its text.
    selecting: Option<i32>,
    /// The scroll view whose thumb the mouse holds, and how far below its top.
    grip: Option<(i32, f32)>,
    /// The mouse went down where dragging it selects the page's texts.
    sweep: Option<Sweep>,
    /// The deepest view the left button holds down, and as JS knows it.
    down: Option<i32>,
    told_down: i32,
    /// Files are dragged over the window: over what, as last told.
    dragging: Option<i32>,
    dropped: Vec<PathBuf>,
    /// The menu open: the focused field's, the page's, or the menu bar's.
    menu: Option<Menu>,
    /// The last click, and how many there were in a row.
    clicked: Option<(Instant, (f32, f32), u32)>,
    heard: Option<Heard>,
    /// Typed while the app hears of a key: taken after it, in order.
    queue: VecDeque<Typed>,
    /// What Space holds down, pressed when it is released.
    held: Option<i32>,
    /// Something a screen reader has not been told, and when it last was.
    untold: bool,
    told: Instant,
    /// The window has the keyboard.
    active: bool,
    icon: CursorIcon,
    ime: bool,
    ime_area: [f32; 4],
}

impl Win {
    fn new(id: i32, title: String) -> Win {
        Win {
            id,
            title,
            screen: None,
            place: None,
            remember: None,
            least: (0.0, 0.0),
            resizable: true,
            frame: true,
            on_top: false,
            maximized: false,
            moved: None,
            holds: None,
            sight: Sight::of(id),
            cursor: AWAY,
            mouse_down: false,
            pressed: None,
            selecting: None,
            grip: None,
            sweep: None,
            down: None,
            told_down: 0,
            dragging: None,
            dropped: Vec::new(),
            menu: None,
            clicked: None,
            heard: None,
            queue: VecDeque::new(),
            held: None,
            untold: true,
            told: Instant::now(),
            // The system says so of the app's own when it is not.
            active: id == 0,
            icon: CursorIcon::Default,
            ime: false,
            ime_area: [0.0; 4],
        }
    }

    /// It was moved, or its size changed.
    fn note_place(&mut self) {
        let Some(screen) = &self.screen else {
            return;
        };
        let window = &screen.window;
        let size = window.inner_size();
        // Out of sight, Windows puts it far away.
        if window.is_minimized() == Some(true) || size.width == 0 || size.height == 0 {
            return;
        }
        let maximized = window.is_maximized();
        match &mut self.place {
            // Its size once it is not is still the one before.
            Some(place) if maximized => place.maximized = true,
            place => {
                let at = window.outer_position().ok();
                *place = Some(Place {
                    at: at.map(|at| (at.x, at.y)),
                    size: size.to_logical::<f64>(window.scale_factor()).into(),
                    maximized,
                });
            }
        }
    }

    fn keep_place(&self) {
        if let (Some(name), Some(place)) = (&self.remember, &self.place) {
            place::set(name, place);
        }
    }

    fn redraw(&self) {
        if let Some(screen) = &self.screen {
            screen.window.request_redraw();
        }
    }
}

/// Where the mouse is when it is not in the window.
const AWAY: (f32, f32) = (-1.0, -100.0);

struct App {
    options: Options,
    gpu: Option<Gpu>,
    /// Its GPU, once ready; and the app's window until then.
    preparing: Receiver<Result<Gpu, String>>,
    boot: Option<Boot>,
    /// Started without its window, which never opened yet.
    asleep: bool,
    /// When it is to open if the icon does not show.
    wakes: Option<Instant>,
    /// When a window last took over from what Windows showed in it.
    fresh: Option<Instant>,
    /// The window all below is about, and the scene looks at (`enter`).
    win: Win,
    /// The others, in no order.
    others: Vec<Win>,
    /// Those to close once their event is over.
    closing: Vec<i32>,
    /// The windows the mouse and the keyboard were last in.
    mouse: i32,
    keyboard: i32,
    /// The app's menu bar, shown in its own window.
    bar: Option<Bar>,
    tray: tray::Tray,
    /// Alt went down, and nothing else was typed since.
    alt: bool,
    #[cfg(target_os = "macos")]
    system_bar: Option<muda::Menu>,
    scene: Scene,
    canvas: vello::Scene,
    started: Instant,
    last_frame: Option<Instant>,
    /// The deepest view under the mouse, as JS knows it; 0 for none.
    over: i32,
    /// The shape the app gives the mouse there.
    shape: Option<CursorIcon>,
    /// The view with the keyboard, and whether it shows, as JS knows them.
    told_focus: (i32, bool),
    modifiers: ModifiersState,
    last_heard: i32,
    /// The keyboard was used last, not the mouse.
    keyed: bool,
    /// What the app gives the keyboard to once it shows, and since when.
    wanted: Option<(String, bool, Instant)>,
    clipboard: SystemClipboard,
    /// The caret's blinking starts over when the text or the focus changes.
    blink: Instant,
    offsets: Vec<(i32, f32)>,
    bench_left: Option<usize>,
    bench_down: bool,
    report: Report,
    failure: Option<String>,
}

/// A selection of the page's texts, under way.
struct Sweep {
    from: (f32, f32),
    /// Where the mouse is, in the window or out of it.
    at: (f32, f32),
    unit: Unit,
    /// The mouse went far enough, or the click alone selects: until then it
    /// may be a press.
    begun: bool,
}

/// How wide the edges that resize a window without a frame are, in dp, and how
/// far from a corner they still resize both ways.
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;

fn edge_at((x, y): (f32, f32), (width, height): (f32, f32)) -> Option<ResizeDirection> {
    use ResizeDirection::{East, North, NorthEast, NorthWest, South, SouthEast, SouthWest, West};
    if x < 0.0 || y < 0.0 || x > width || y > height {
        return None;
    }
    let near = |within: f32| {
        (
            x < within,
            x > width - within,
            y < within,
            y > height - within,
        )
    };
    let (left, right, top, bottom) = near(EDGE);
    if !(left || right || top || bottom) {
        return None;
    }
    Some(match near(CORNER) {
        (true, _, true, _) => NorthWest,
        (_, true, true, _) => NorthEast,
        (true, _, _, true) => SouthWest,
        (_, true, _, true) => SouthEast,
        _ if left => West,
        _ if right => East,
        _ if top => North,
        _ => South,
    })
}

/// How far the mouse goes, held down, before it selects.
const SWEEP_SLOP: f32 = 3.0;
/// A drag out of what scrolls scrolls it: dp a second, for each dp out.
const SWEEP_SPEED: f32 = 12.0;
const SWEEP_FASTEST: f32 = 2400.0;

/// A box of a view's own space in the window: x, y, width, height.
fn shown_at(place: Affine, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let (x, y, w, h) = (f64::from(x), f64::from(y), f64::from(w), f64::from(h));
    let shown = place.transform_rect_bbox(Rect::new(x, y, x + w, y + h));
    [shown.x0, shown.y0, shown.width(), shown.height()].map(|v| v as f32)
}

/// Run the window until it closes. Blocks: call it on the main thread.
pub fn run(options: Options) -> Result<Report, String> {
    let preparing = prepare();
    gesture::with(|g| g.mouse = true);
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    PROXY
        .set(event_loop.create_proxy())
        .map_err(|_| "a window is already open".to_owned())?;
    #[cfg(target_os = "macos")]
    let _delegate = crate::macopen::listen();
    let mut app = App {
        gpu: None,
        preparing,
        boot: None,
        asleep: options.hidden,
        wakes: options.hidden.then(|| Instant::now() + ICON_SHOWS),
        fresh: None,
        win: Win::new(0, options.title.clone()),
        options,
        others: Vec::new(),
        closing: Vec::new(),
        mouse: 0,
        keyboard: 0,
        bar: None,
        tray: tray::Tray::default(),
        alt: false,
        #[cfg(target_os = "macos")]
        system_bar: None,
        scene: Scene::default(),
        canvas: vello::Scene::new(),
        started: Instant::now(),
        last_frame: None,
        over: 0,
        shape: None,
        told_focus: (0, false),
        modifiers: ModifiersState::empty(),
        last_heard: 0,
        keyed: false,
        wanted: None,
        clipboard: SystemClipboard::default(),
        blink: Instant::now(),
        offsets: Vec::new(),
        bench_left: None,
        bench_down: true,
        report: Report::default(),
        failure: None,
    };
    app.win.frame = app.options.frame;
    if app.options.bench_frames == 0 {
        app.win.remember = Some(place::MAIN.to_owned());
    }
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    for win in app.others.iter().chain([&app.win]) {
        win.keep_place();
    }
    match app.failure {
        Some(failure) => Err(failure),
        None => Ok(app.report),
    }
}

/// What a window is opened with.
struct Look<'a> {
    id: i32,
    title: &'a str,
    size: (f64, f64),
    /// It cannot go under it; 0 is none.
    least: (f64, f64),
    resizable: bool,
    frame: bool,
    on_top: bool,
    place: Option<Place>,
}

/// The app's, built in (`ORBIT_APP_ICON`, see build.rs).
fn icon() -> Option<winit::window::Icon> {
    let icon = splash::icon()?;
    let (width, height) = icon.dimensions();
    winit::window::Icon::from_rgba(icon.into_raw(), width, height).ok()
}

/// Tell the system which app a window is of: it finds its icon by that.
#[cfg(all(unix, not(target_os = "macos")))]
fn named(attributes: WindowAttributes) -> WindowAttributes {
    let Some(id) = crate::folders::id() else {
        return attributes;
    };
    // The same call for X11 and for Wayland.
    let attributes = winit::platform::x11::WindowAttributesExtX11::with_name(attributes, id, id);
    winit::platform::wayland::WindowAttributesExtWayland::with_name(attributes, id, id)
}

/// The taskbar's icon, which is not the title bar's.
#[cfg(windows)]
fn named(attributes: WindowAttributes) -> WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    // Without the system's frame, still its shadow: nothing else sets the
    // window apart from what is under it.
    attributes
        .with_taskbar_icon(icon())
        .with_undecorated_shadow(true)
}

#[cfg(target_os = "macos")]
const fn named(attributes: WindowAttributes) -> WindowAttributes {
    attributes
}

fn monitors(event_loop: &ActiveEventLoop) -> Vec<Monitor> {
    let first = event_loop.primary_monitor();
    let all = event_loop.available_monitors();
    let all = first
        .clone()
        .into_iter()
        .chain(all.filter(|one| first.as_ref() != Some(one)));
    all.map(|one| Monitor {
        at: one.position().into(),
        size: one.size().into(),
        scale: one.scale_factor(),
    })
    .collect()
}

fn placed(attributes: WindowAttributes, place: Place) -> WindowAttributes {
    match place.at {
        Some((x, y)) => attributes.with_position(PhysicalPosition::new(x, y)),
        None => attributes,
    }
}

const fn level(on_top: bool) -> WindowLevel {
    if on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

/// Make a window, with what tells a screen reader of it. Nothing draws in it.
fn make(event_loop: &ActiveEventLoop, look: &Look) -> Result<Boot, String> {
    let attributes = Window::default_attributes()
        .with_title(look.title)
        .with_resizable(look.resizable)
        .with_decorations(look.frame)
        .with_window_level(level(look.on_top))
        .with_window_icon(icon())
        // Shown once a screen reader can see it.
        .with_visible(false)
        .with_inner_size(LogicalSize::new(look.size.0, look.size.1))
        .with_min_inner_size(LogicalSize::new(look.least.0, look.least.1));
    let attributes = match look.place {
        Some(place) => placed(attributes, place),
        None => attributes,
    };
    let window = event_loop.create_window(named(attributes));
    let window = Arc::new(window.map_err(|e| e.to_string())?);
    let access = Access(look.id);
    let access =
        accesskit_winit::Adapter::with_direct_handlers(event_loop, &window, access, access, access);
    window.set_visible(true);
    // Once shown: X11 heeds it from then on.
    if look.place.is_some_and(|place| place.maximized) {
        window.set_maximized(true);
    }
    Ok(Boot {
        window,
        access,
        splash: None,
        heard: Vec::new(),
    })
}

/// Start what draws, on a thread of its own: the app's JS starts meanwhile,
/// and the window shows a splash.
fn prepare() -> Receiver<Result<Gpu, String>> {
    let (tell, ready) = channel();
    let work = move || {
        // Vulkan, Metal or Direct3D: looking for OpenGL too takes as long again,
        // and is left to `Gpu::of`, for the computers without any of them.
        let mut context = RenderContext {
            instance: wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
                ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
            }),
            devices: Vec::new(),
        };
        let device = pollster::block_on(context.device(None));
        let gpu = device
            .ok_or_else(|| "no GPU to draw with".to_owned())
            .and_then(|device| Gpu::new(context, device));
        let _ = tell.send(gpu);
        if let Some(proxy) = PROXY.get() {
            let _ = proxy.send_event(());
        }
    };
    let _ = std::thread::Builder::new()
        .name("gpu".to_owned())
        .spawn(work);
    ready
}

/// What draws in this window: what does already, or what is ready if it can.
fn gpu_in<'a>(
    gpu: &'a mut Option<Gpu>,
    ready: Option<Gpu>,
    window: &Arc<Window>,
) -> Result<&'a mut Gpu, String> {
    if gpu.is_none() {
        let ready = ready.and_then(|mut gpu| gpu.suits(window).then_some(gpu));
        *gpu = Some(ready.map_or_else(|| Gpu::of(window), Ok)?);
    }
    gpu.as_mut().ok_or_else(|| "no GPU to draw with".to_owned())
}

/// A small picture with some of all there is to draw.
fn sample() -> vello::Scene {
    let mut scene = vello::Scene::new();
    let whole = kurbo::Rect::new(0.0, 0.0, 64.0, 64.0);
    let round = whole.inset(-8.0).to_rounded_rect(6.0);
    let still = kurbo::Affine::IDENTITY;
    let blue = peniko::Color::from_rgb8(0, 0, 255);
    let blend = peniko::Gradient::new_linear((0.0, 0.0), (64.0, 0.0)).with_stops([WHITE, blue]);
    scene.fill(peniko::Fill::NonZero, still, blue, None, &round);
    scene.push_clip_layer(peniko::Fill::NonZero, still, &round);
    scene.fill(peniko::Fill::NonZero, still, &blend, None, &whole);
    scene.pop_layer();
    scene.draw_blurred_rounded_rect(still, whole.inset(-16.0), blue, 4.0, 3.0);
    scene.stroke(&kurbo::Stroke::new(2.0), still, blue, None, &round);
    scene
}

impl Gpu {
    /// What draws on `device`, its programs compiled. Slow: the first time on
    /// a computer above all, before its driver keeps them.
    fn new(context: RenderContext, device: usize) -> Result<Gpu, String> {
        let handle = &context.devices[device];
        let options = RendererOptions {
            antialiasing_support: AaSupport::area_only(),
            ..RendererOptions::default()
        };
        // All the cores, but where vello wants one: the app waits for it.
        let options = RendererOptions {
            num_init_threads: options
                .num_init_threads
                .or_else(|| std::thread::available_parallelism().ok()),
            ..options
        };
        let mut renderer = Renderer::new(&handle.device, options).map_err(|e| e.to_string())?;
        let room = Room::new(handle.device.limits().max_storage_buffer_binding_size);
        // Some drivers compile a program when it first runs.
        let target = handle.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let params = RenderParams {
            base_color: WHITE,
            width: 64,
            height: 64,
            antialiasing_method: AaConfig::Area,
        };
        renderer
            .render_in_room(
                &handle.device,
                &handle.queue,
                &sample(),
                &target.create_view(&wgpu::TextureViewDescriptor::default()),
                &params,
                &room.sizes(),
            )
            .map_err(|e| e.to_string())?;
        handle
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        Ok(Gpu {
            context,
            renderer,
            device,
            room,
        })
    }

    /// Draw in a window from now on. Returns the GPU's name too.
    fn show(&mut self, boot: Boot, uncapped: bool) -> Result<(Screen, String), String> {
        let Boot { window, access, .. } = boot;
        let size = window.inner_size();
        let mode = if uncapped {
            PresentMode::AutoNoVsync
        } else {
            PresentMode::AutoVsync
        };
        let (width, height) = (size.width.max(1), size.height.max(1));
        let surface = self
            .context
            .create_surface(window.clone(), width, height, mode);
        let mut surface = pollster::block_on(surface).map_err(|e| e.to_string())?;
        // One frame in flight: a wheel notch shows a frame sooner.
        surface.config.desired_maximum_frame_latency = 1;
        self.context.configure_surface(&surface);
        if self.device != surface.dev_id {
            return Err("the window is on another GPU than the first".to_owned());
        }
        let info = self.context.devices[surface.dev_id].adapter().get_info();
        let screen = Screen {
            surface,
            window,
            access,
            blank: true,
        };
        Ok((screen, format!("{} ({:?})", info.name, info.backend)))
    }

    /// Whether it can draw in this window. A computer may have several GPUs,
    /// and the one taken before there was a window not be the window's.
    fn suits(&mut self, window: &Arc<Window>) -> bool {
        let Ok(surface) = self.context.instance.create_surface(window.clone()) else {
            return false;
        };
        pollster::block_on(self.context.device(Some(&surface))) == Some(self.device)
    }

    /// The window's own, looked for from it.
    fn of(window: &Arc<Window>) -> Result<Gpu, String> {
        let mut context = RenderContext::new();
        let surface = context.instance.create_surface(window.clone());
        let surface = surface.map_err(|e| e.to_string())?;
        let device = pollster::block_on(context.device(Some(&surface)));
        let device = device.ok_or("no GPU to draw with")?;
        Gpu::new(context, device)
    }
}

impl Gpu {
    /// Draw `canvas` and show it. Returns the ms spent waiting for the
    /// screen, or None when there was no surface to draw on this time.
    fn present(
        &mut self,
        screen: &mut Screen,
        canvas: &vello::Scene,
    ) -> Result<Option<f64>, String> {
        let config = &screen.surface.config;
        let (width, height) = (config.width, config.height);
        let asked = Instant::now();
        let frame = match screen.surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.context.configure_surface(&screen.surface);
                screen.window.request_redraw();
                return Ok(None);
            }
            _ => return Ok(None),
        };
        let waited = ms_since(asked);
        let device = &self.context.devices[screen.surface.dev_id];
        // What earlier frames needed: known by now, and never waited for.
        self.room.collect();
        loop {
            if self.room.resized() {
                self.renderer.forget_buffers();
            }
            let usage = self
                .renderer
                .render_in_room(
                    &device.device,
                    &device.queue,
                    canvas,
                    &screen.surface.target_view,
                    &RenderParams {
                        base_color: WHITE,
                        width,
                        height,
                        antialiasing_method: AaConfig::Area,
                    },
                    &self.room.sizes(),
                )
                .map_err(|e| e.to_string())?;
            self.room.sent(usage);
            // A frame that lacked room shows the one before; there must be one.
            if !screen.blank {
                break;
            }
            device
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| e.to_string())?;
            if self.room.collect() != Some(Outcome::Again) {
                screen.blank = false;
                break;
            }
        }
        let target = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.device.create_command_encoder(&Default::default());
        screen.surface.blitter.copy(
            &device.device,
            &mut encoder,
            &screen.surface.target_view,
            &target,
        );
        device.queue.submit([encoder.finish()]);
        screen.window.pre_present_notify();
        device.queue.present(frame);
        Ok(Some(waited))
    }

    /// After the last frame for a while: true if it has to be drawn again,
    /// with the room it lacked.
    fn settle(&mut self) -> Result<bool, String> {
        self.context.devices[self.device]
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        Ok(self.room.collect() == Some(Outcome::Again))
    }
}

fn ms_since(at: Instant) -> f64 {
    at.elapsed().as_secs_f64() * 1e3
}

impl App {
    fn now_ns(&self) -> i64 {
        self.started.elapsed().as_nanos() as i64
    }

    fn scale(&self) -> f64 {
        self.win
            .screen
            .as_ref()
            .map_or(1.0, |s| s.window.scale_factor())
    }

    fn redraw(&self) {
        self.win.redraw();
    }

    fn redraw_all(&self) {
        self.win.redraw();
        for other in &self.others {
            other.redraw();
        }
    }

    /// Be about the window at `index` of the others, which gets its place.
    fn enter_other(&mut self, index: usize) {
        self.scene.swap(&mut self.win.sight);
        std::mem::swap(&mut self.win, &mut self.others[index]);
        self.scene.swap(&mut self.win.sight);
    }

    /// Be about this window. False when there is none.
    fn enter(&mut self, id: i32) -> bool {
        if self.win.id != id {
            let index = self.others.iter().position(|win| win.id == id);
            let Some(index) = index else { return false };
            self.enter_other(index);
        }
        true
    }

    /// `act` in each window, then back in this one.
    fn in_each(&mut self, mut act: impl FnMut(&mut App)) {
        let here = self.win.id;
        act(self);
        for index in 0..self.others.len() {
            self.enter_other(index);
            act(self);
        }
        self.enter(here);
    }

    /// How much of the window the menu bar takes, in dp: the app is under it.
    fn top(&self) -> f32 {
        if self.win.id == 0 && self.bar.is_some() {
            menubar::HEIGHT
        } else {
            0.0
        }
    }

    /// The size of what is under the menu bar.
    fn room(&self) -> Option<(f32, f32)> {
        let window = &self.win.screen.as_ref()?.window;
        let size = window.inner_size().to_logical::<f32>(window.scale_factor());
        Some((size.width, (size.height - self.top()).max(1.0)))
    }

    /// Tell JS of the window's size.
    fn tell_size(&self) {
        let Some((width, height)) = self.room() else {
            return;
        };
        match (self.win.id, self.scene.root) {
            (0, _) => viewport_changed(width, height),
            (_, Some(root)) => dispatch(Event {
                tag: root,
                ..viewport_event(width, height)
            }),
            _ => {}
        }
    }

    /// The user closes the window: the app's own ends it, unless its icon by
    /// the clock keeps it, and it has the last word on the others.
    fn asked_to_close(&mut self, event_loop: &ActiveEventLoop) {
        match self.win.id {
            0 if self.tray.keeps() => self.hide(),
            0 => event_loop.exit(),
            id => windows::asked_to_close(id),
        }
    }

    fn open_other(&mut self, event_loop: &ActiveEventLoop, asked: Asked) {
        let kept = asked.remember.as_deref().and_then(place::of);
        let place = kept.map(|kept| {
            let mut kept = kept.on(&monitors(event_loop));
            if !asked.resizable {
                kept.size = (asked.width, asked.height);
                kept.maximized = false;
            }
            kept
        });
        let look = Look {
            id: asked.id,
            title: &asked.title,
            size: place.map_or((asked.width, asked.height), |place| place.size),
            least: asked.least,
            resizable: asked.resizable,
            frame: asked.frame,
            on_top: asked.on_top,
            place,
        };
        let shown = make(event_loop, &look).and_then(|boot| {
            // Before the app's own window, there may be no GPU yet.
            let ready = match self.gpu {
                Some(_) => None,
                None => self.preparing.recv().ok().and_then(Result::ok),
            };
            let gpu = gpu_in(&mut self.gpu, ready, &boot.window)?;
            gpu.show(boot, self.options.uncapped)
        });
        match shown {
            Ok((screen, _)) => {
                let mut win = Win::new(asked.id, asked.title);
                win.screen = Some(screen);
                win.place = place;
                win.remember = asked.remember;
                (win.least, win.resizable) = (asked.least, asked.resizable);
                (win.frame, win.on_top) = (asked.frame, asked.on_top);
                self.others.push(win);
                self.fresh = cfg!(windows).then(Instant::now);
                // The window manager had the last word on the size.
                let here = self.win.id;
                self.enter_other(self.others.len() - 1);
                self.tell_size();
                self.tell_maximized(false);
                self.redraw();
                self.enter(here);
            }
            Err(why) => windows::failed(asked.id, &why),
        }
    }

    /// Drop the windows the app closed.
    fn close_others(&mut self, event_loop: &ActiveEventLoop) {
        for id in std::mem::take(&mut self.closing) {
            self.enter(0);
            if id == 0 {
                self.drop_menu();
                let gone = Win::new(0, std::mem::take(&mut self.win.title));
                let was = std::mem::replace(&mut self.win, gone);
                self.win.place = was.place;
                self.win.remember = was.remember;
                self.win.least = was.least;
                (self.win.frame, self.win.on_top) = (was.frame, was.on_top);
                self.win.sight = was.sight;
                self.win.active = false;
                self.let_go();
                // No frame says when the next one is.
                event_loop.set_control_flow(ControlFlow::Wait);
                continue;
            }
            self.others.retain(|win| win.id != id);
            if self.mouse == id {
                self.mouse = 0;
            }
            if self.keyboard == id {
                self.keyboard = 0;
            }
        }
    }

    /// Close the app's own window, not the app. On Wayland no window can hide:
    /// it goes, on every system, and what the GPU keeps for it.
    fn hide(&mut self) {
        self.win.note_place();
        self.win.keep_place();
        if let Some(screen) = &self.win.screen {
            screen.window.set_visible(false);
            self.closing.push(0);
        }
    }

    /// Whether the app's own window is closed, and the app goes on.
    fn hidden(&self) -> bool {
        let mut all = self.others.iter().chain([&self.win]);
        let own = all.find(|win| win.id == 0);
        let ran = self.asleep || self.gpu.is_some();
        ran && self.boot.is_none() && own.is_some_and(|win| win.screen.is_none())
    }

    /// Open the app's own window again, where it was.
    fn unhide(&mut self, event_loop: &ActiveEventLoop) {
        let here = self.win.id;
        self.enter(0);
        self.reopen(event_loop);
        self.enter(here);
    }

    fn reopen(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(screen) = &self.win.screen {
            // It was about to go.
            if self.closing.contains(&0) {
                self.closing.retain(|id| *id != 0);
                screen.window.set_visible(true);
            }
            return;
        }
        if self.asleep {
            return self.open_own(event_loop);
        }
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let place = self.win.place.map(|at| at.on(&monitors(event_loop)));
        let look = Look {
            id: 0,
            title: &self.win.title,
            size: place.map_or((self.options.width, self.options.height), |place| {
                place.size
            }),
            least: self.win.least,
            resizable: true,
            frame: self.win.frame,
            on_top: self.win.on_top,
            place,
        };
        let shown = make(event_loop, &look).and_then(|boot| gpu.show(boot, self.options.uncapped));
        match shown {
            Ok((screen, _)) => self.win.screen = Some(screen),
            Err(why) => return self.fail(event_loop, why),
        }
        self.win.untold = true;
        self.fresh = cfg!(windows).then(Instant::now);
        self.tell_size();
        self.tell_maximized(true);
        self.redraw();
    }

    /// The app's menu bar, or none.
    fn set_bar(&mut self, said: &Value) {
        let locale = sys_locale::get_locale().unwrap_or_default();
        // It was read once already, by what posted it.
        let bar = Bar::read(said, &locale).unwrap_or(None);
        #[cfg(target_os = "macos")]
        {
            match crate::macmenu::show(bar.as_ref(), &self.options.title) {
                Ok(menu) => self.system_bar = Some(menu),
                Err(error) => eprintln!("the menu bar failed: {error}"),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let here = self.win.id;
            self.enter(0);
            let (before, open) = (self.top(), self.bar.as_ref().and_then(|bar| bar.open));
            let chosen = self.win.menu.as_ref().and_then(Menu::chosen_of_all);
            self.bar = bar;
            if self.top() != before {
                self.tell_size();
            }
            // What is open stays so, as it is now.
            if let Some(open) = open {
                self.drop_menu();
                self.open_title(open);
                if let (Some(menu), Some(chosen)) = (&mut self.win.menu, chosen) {
                    menu.choose_of_all(chosen);
                }
            }
            self.win.untold = true;
            self.redraw();
            self.enter(here);
        }
    }

    /// Open the menu of a title of the bar.
    fn open_title(&mut self, at: usize) {
        let Some(window) = self.room() else { return };
        let picked = self.scene.has_picked();
        let focus = self.scene.focus;
        let field = focus.and_then(|tag| self.scene.field(tag));
        let can = |command: Command| match &field {
            Some(field) => field.can(command),
            None => command == Command::SelectAll || (command == Command::Copy && picked),
        };
        let Some(bar) = self.bar.as_mut().filter(|bar| at < bar.titles.len()) else {
            return;
        };
        bar.open = Some(at);
        self.win.menu = Some(bar.menu(at, &can, window));
        self.win.untold = true;
        self.shape_cursor();
        self.redraw();
    }

    fn drop_menu(&mut self) {
        self.win.menu = None;
        if let Some(bar) = self.bar.as_mut().filter(|_| self.win.id == 0) {
            bar.open = None;
        }
    }

    /// The menu open is the bar's.
    fn on_bar(&self) -> Option<usize> {
        let bar = self.bar.as_ref().filter(|_| self.win.id == 0)?;
        bar.open.filter(|_| self.win.menu.is_some())
    }

    /// The title of the bar's under the mouse.
    fn title_under(&self) -> Option<usize> {
        let (x, y) = self.win.cursor;
        let bar = self.bar.as_ref().filter(|_| self.win.id == 0)?;
        bar.at(x, y)
    }

    /// The menu beside the one open.
    fn next_title(&mut self, back: bool) {
        let (Some(at), Some(bar)) = (self.on_bar(), &self.bar) else {
            return;
        };
        let count = bar.titles.len();
        self.open_title((at + if back { count - 1 } else { 1 }) % count);
        if let Some(menu) = &mut self.win.menu {
            menu.end(false);
        }
    }

    /// Alt alone, F10, or Alt with a title's first letter.
    fn bar_takes(&mut self, event: &KeyEvent, modifiers: ModifiersState) -> bool {
        let pressed = event.state == ElementState::Pressed;
        let alt = event.logical_key == Key::Named(NamedKey::Alt);
        let was = std::mem::replace(&mut self.alt, alt && pressed);
        if self.top() == 0.0 || self.win.menu.is_some() {
            // The Alt that closes a menu opens none.
            self.alt = false;
            return false;
        }
        let at = match &event.logical_key {
            Key::Named(NamedKey::Alt) if !pressed && was => Some(0),
            Key::Named(NamedKey::F10) if pressed && modifiers.is_empty() => Some(0),
            Key::Character(typed) if pressed && modifiers == ModifiersState::ALT => {
                self.bar.as_ref().and_then(|bar| bar.lettered(typed))
            }
            _ => None,
        };
        let Some(at) = at else { return false };
        self.open_title(at);
        if let Some(menu) = &mut self.win.menu {
            menu.end(false);
        }
        true
    }

    /// Do what an item of a menu says.
    fn act(&mut self, act: Act, tag: Option<i32>) {
        match act {
            Act::Do(command) => {
                let tag = tag.or(self.scene.focus);
                if let Some((tag, field)) = tag.and_then(|tag| Some((tag, self.scene.field(tag)?)))
                {
                    field.run(command, &mut self.clipboard);
                    self.hand_pasted(tag);
                } else if command == Command::Copy {
                    self.copy_picked();
                } else if command == Command::SelectAll {
                    self.scene.pick_all();
                }
            }
            Act::Mend(fix) => {
                if let Some(field) = tag.and_then(|tag| self.scene.field(tag)) {
                    field.mend(&fix);
                }
            }
            Act::Learn(word) => {
                let fields = self.scene.views.values_mut();
                for field in fields.filter_map(|view| view.field.as_mut()) {
                    field.learnt(&word);
                }
                spell::learn(&word);
            }
            Act::App(id) => windows::chosen(id),
            Act::Close if self.win.id == 0 => post(Post::Close(0)),
            Act::Show => post(Post::Raise(0)),
            Act::Close => windows::asked_to_close(self.win.id),
            Act::Quit => post(Post::Quit(0)),
            Act::Minimize => {
                if let Some(screen) = &self.win.screen {
                    screen.window.set_minimized(true);
                }
            }
            Act::More => {}
        }
    }

    /// Until the GPU is ready.
    fn booting(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        let Some(boot) = &mut self.boot else {
            return;
        };
        boot.access.process_event(&boot.window, &event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if let Some(splash) = &mut boot.splash {
                    splash.draw(boot.window.inner_size(), boot.window.scale_factor());
                }
                event_loop.set_control_flow(ControlFlow::wait_duration(splash::TICK));
                self.boot(event_loop);
            }
            // Asked of the window when it is over.
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                boot.window.request_redraw();
            }
            WindowEvent::Focused(_)
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::CursorMoved { .. }
            | WindowEvent::CursorLeft { .. } => boot.heard.push(event),
            // Not what is pressed or typed: the user does not see on what.
            _ => {}
        }
    }

    /// Draw the app from now on, if both it and the GPU are ready.
    fn boot(&mut self, event_loop: &ActiveEventLoop) {
        // The splash stays until the app has something to show, or waits for a
        // frame to go on.
        let idle = lock(&POSTS).is_empty()
            && !JS_FRAME.load(Ordering::Acquire)
            && self.scene.root.is_none();
        if self.boot.is_none() || idle {
            return;
        }
        let ready = match self.preparing.try_recv() {
            Err(TryRecvError::Empty) if self.gpu.is_none() => return,
            ready => ready.ok().and_then(Result::ok),
        };
        let Some(mut boot) = self.boot.take() else {
            return;
        };
        // One at a time draws in a window.
        boot.splash = None;
        let heard = std::mem::take(&mut boot.heard);
        let gpu = gpu_in(&mut self.gpu, ready, &boot.window);
        let size = boot.window.inner_size();
        let id = boot.window.id();
        let shown = gpu.and_then(|gpu| gpu.show(boot, self.options.uncapped));
        match shown {
            Ok((screen, adapter)) => {
                self.win.screen = Some(screen);
                self.report.adapter = adapter;
            }
            Err(failure) => return self.fail(event_loop, failure),
        }
        event_loop.set_control_flow(ControlFlow::Wait);
        self.fresh = cfg!(windows).then(Instant::now);
        // The window manager had the last word on the size.
        self.win.note_place();
        self.resized(size);
        self.redraw_all();
        for event in heard {
            self.window_event(event_loop, id, event);
        }
    }

    /// Open the app's own window for the first time.
    fn open_own(&mut self, event_loop: &ActiveEventLoop) {
        (self.asleep, self.wakes) = (false, None);
        let place = self.options.place.map(|at| at.on(&monitors(event_loop)));
        self.win.place = place;
        let look = Look {
            id: 0,
            title: &self.win.title,
            size: place.map_or((self.options.width, self.options.height), |place| {
                place.size
            }),
            least: self.win.least,
            resizable: true,
            frame: self.win.frame,
            on_top: self.win.on_top,
            place,
        };
        match make(event_loop, &look) {
            Ok(mut boot) => {
                boot.splash = Splash::new(&boot.window);
                boot.window.request_redraw();
                self.boot = Some(boot);
            }
            Err(failure) => self.fail(event_loop, failure),
        }
    }

    /// Asleep, and nothing shows that the app runs: its window does.
    fn wake(&mut self, event_loop: &ActiveEventLoop) {
        let Some(until) = self.wakes else { return };
        if Instant::now() < until {
            return event_loop.set_control_flow(ControlFlow::WaitUntil(until));
        }
        self.wakes = None;
        event_loop.set_control_flow(ControlFlow::Wait);
        if !self.tray.keeps() {
            self.unhide(event_loop);
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, failure: String) {
        self.failure = Some(failure);
        event_loop.exit();
    }

    fn resized(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        let (Some(gpu), Some(screen)) = (&mut self.gpu, &mut self.win.screen) else {
            return;
        };
        gpu.context
            .resize_surface(&mut screen.surface, size.width, size.height);
        screen.blank = true;
        self.drop_menu();
        self.tell_size();
        self.redraw();
    }

    fn touch(&mut self, action: u8) {
        let (x, y) = self.win.cursor;
        let hit = if action == gesture::DOWN && !self.scene.disabled_at(x, y) {
            self.scene.path_at(x, y).last().copied().unwrap_or(0)
        } else {
            0
        };
        let now = self.now_ns();
        let mut commands = Vec::new();
        gesture::with(|g| g.touch(action, x, y, now, hit, &mut commands));
        self.obey(&commands);
        self.redraw();
    }

    /// The recognizer's commands: press feedback, and events for JS.
    fn obey(&mut self, commands: &[u8]) {
        let mut r = Reader::new(commands);
        while let Some(code) = r.u8() {
            let Some(tag) = r.i32() else { return };
            match code {
                gesture::CMD_PRESSED => {
                    let on = r.u8() == Some(1);
                    let _ = (r.f32(), r.f32());
                    if let Some(old) = self.win.pressed.take() {
                        self.set_pressed(old, false);
                    }
                    self.set_pressed(tag, on);
                    self.win.pressed = on.then_some(tag);
                }
                gesture::CMD_EVENT => {
                    let (Some(kind), Some(data)) = (r.str(), r.str()) else {
                        return;
                    };
                    dispatch(Event {
                        tag,
                        kind: kind.to_owned(),
                        x: 0.0,
                        y: 0.0,
                        data: data.to_owned(),
                    });
                }
                // A mouse drag does not scroll: there is nothing to cancel.
                gesture::CMD_CLAIM => {}
                _ => return,
            }
        }
    }

    fn set_pressed(&mut self, tag: i32, on: bool) {
        if let Some(view) = self.scene.views.get_mut(&tag) {
            view.pressed = on;
        }
    }

    /// An event of a field, with its text.
    fn tell(tag: i32, kind: &str, text: String) {
        dispatch(Event {
            tag,
            kind: kind.to_owned(),
            x: 0.0,
            y: 0.0,
            data: text,
        });
    }

    /// Give the keyboard to a view, or to none.
    fn focus(&mut self, tag: Option<i32>, ring: bool) {
        self.scene.ring = ring;
        self.drop_menu();
        self.let_go();
        if self.scene.focus == tag {
            return;
        }
        if let Some(old) = self.scene.focus {
            if let Some(field) = self.scene.field(old) {
                field.settle();
            }
            self.changed();
            if let Some(field) = self.scene.field(old) {
                Self::tell(old, "topBlur", field.value());
            }
        }
        if let Some(tag) = tag {
            self.scene.entering(tag);
            if self.scene.field(tag).is_some() {
                self.scene.picked = None;
            }
        }
        self.scene.focus = tag;
        self.tell_states(false);
        if let Some((tag, field)) = tag.and_then(|tag| Some((tag, self.scene.field(tag)?))) {
            Self::tell(tag, "topFocus", field.value());
        }
        self.changed();
    }

    /// After anything done to the focused field: its caret shows, and JS
    /// hears of its new text.
    fn changed(&mut self) {
        self.blink = Instant::now();
        self.win.untold = true;
        if let Some(tag) = self.scene.focus {
            if let Some(text) = self.scene.field(tag).and_then(|field| field.take_change()) {
                Self::tell(tag, "topChange", text);
            }
        }
        self.redraw();
    }

    /// A press of `tag`, from the keyboard or from a screen reader.
    fn press(&mut self, tag: i32) {
        let place = self.scene.place_of(tag);
        let size = self.scene.views.get(&tag).map(|view| view.frame);
        let (Some(place), Some([_, _, w, h])) = (place, size) else {
            return;
        };
        let at = place * Point::new(f64::from(w / 2.0), f64::from(h / 2.0));
        let middle = serde_json::json!({ "pageX": at.x, "pageY": at.y });
        Self::tell(tag, "topPress", middle.to_string());
    }

    /// Tell JS what a button goes down on: what is open elsewhere may close.
    fn tell_down(&self) {
        let (x, y) = self.win.cursor;
        let on = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        Self::tell(on, "topDown", String::new());
    }

    /// Tell JS where the mouse and the keyboard are, when that changed.
    /// `moved`: the mouse did, rather than what is under it.
    fn tell_states(&mut self, moved: bool) {
        let (x, y) = self.win.cursor;
        let over = match self.win.menu {
            Some(_) => 0,
            None => self.scene.path_at(x, y).last().copied().unwrap_or(0),
        };
        if self.over != over && self.mouse == self.win.id {
            self.over = over;
            let how = if moved { "moved" } else { "" };
            Self::tell(over, "topHover", how.to_owned());
        }
        let down = self.win.held.or(self.win.down).unwrap_or(0);
        if self.win.told_down != down {
            self.win.told_down = down;
            Self::tell(down, "topActive", String::new());
        }
        if self.keyboard != self.win.id {
            return;
        }
        let focus = self
            .scene
            .focus
            .filter(|tag| self.scene.views.contains_key(tag));
        // As in a browser, a field always shows that it has the keyboard.
        let shown = focus.is_some_and(|tag| self.scene.ring || self.scene.field(tag).is_some());
        let focused = (focus.unwrap_or(0), shown);
        if self.told_focus != focused {
            self.told_focus = focused;
            let how = if shown { "visible" } else { "" };
            Self::tell(focused.0, "topFocused", how.to_owned());
        }
    }

    fn do_with(&mut self, deed: Deed) {
        let window = self.win.screen.as_ref().map(|screen| &screen.window);
        match deed {
            Deed::Frame(on) => {
                self.win.frame = on;
                if let Some(window) = window {
                    window.set_decorations(on);
                }
            }
            Deed::OnTop(on) => {
                self.win.on_top = on;
                if let Some(window) = window {
                    window.set_window_level(level(on));
                }
            }
            Deed::Minimize => {
                if let Some(window) = window {
                    window.set_minimized(true);
                }
            }
            Deed::Maximize(on) => {
                if let Some(window) = window {
                    window.set_maximized(on.unwrap_or_else(|| !window.is_maximized()));
                }
            }
            Deed::Tell => self.tell_maximized(true),
        }
    }

    /// Tell JS whether the window is maximized: when that changed, or `anyway`.
    fn tell_maximized(&mut self, anyway: bool) {
        let Some(screen) = &self.win.screen else {
            return;
        };
        let on = screen.window.is_maximized();
        if anyway || self.win.maximized != on {
            self.win.maximized = on;
            windows::maximized(self.win.id, on);
        }
    }

    /// The edge under the mouse that resizes a window without the system's
    /// frame. A Mac's has the system's own.
    fn edge(&self) -> Option<ResizeDirection> {
        let win = &self.win;
        if win.frame || !win.resizable || win.maximized || cfg!(target_os = "macos") {
            return None;
        }
        let size = win.screen.as_ref()?.window.inner_size();
        let size = size.to_logical::<f32>(self.scale());
        let (x, y) = (win.cursor.0, win.cursor.1 + self.top());
        edge_at((x, y), (size.width, size.height))
    }

    /// The left button goes down where it moves or resizes the window.
    fn hold(&mut self) -> bool {
        let at = self.win.cursor;
        let edge = self.edge();
        if edge.is_none() && !self.scene.drags_at(at.0, at.1) {
            return false;
        }
        self.tell_down();
        let last = self.win.moved.replace((Instant::now(), at));
        let (within, apart) = DOUBLE_CLICK;
        let again = last.is_some_and(|(when, from)| {
            when.elapsed() < within && (at.0 - from.0).hypot(at.1 - from.1) < apart
        });
        if edge.is_none() && again && self.win.resizable {
            self.win.moved = None;
            self.do_with(Deed::Maximize(None));
        } else {
            self.win.holds = Some((at, edge));
        }
        true
    }

    /// The mouse moves with the window held: the system does the rest, until
    /// the button is released. Not before: a release that comes before the
    /// system takes over is lost, and the window sticks to the mouse.
    fn haul(&mut self) -> bool {
        let Some((from, edge)) = self.win.holds else {
            return false;
        };
        let (x, y) = self.win.cursor;
        if (x - from.0).hypot(y - from.1) < SWEEP_SLOP {
            return true;
        }
        self.win.holds = None;
        self.win.moved = None;
        if let Some(screen) = &self.win.screen {
            // A system that cannot leaves the window where it is.
            let _ = match edge {
                Some(edge) => screen.window.drag_resize_window(edge),
                None => screen.window.drag_window(),
            };
        }
        true
    }

    /// The mouse's shape for what is under it.
    fn shape_cursor(&mut self) {
        let ours = self.win.menu.is_some() || self.win.cursor.1 < 0.0 || self.scene.grip.is_some();
        let (x, y) = self.win.cursor;
        let icon = if let Some(edge) = self.edge().filter(|_| !self.win.mouse_down) {
            edge.into()
        } else if ours {
            CursorIcon::Default
        } else if let Some(shape) = self.shape {
            shape
        } else if self.scene.drags_at(x, y) {
            CursorIcon::Default
        } else if self.field_under().is_some() || self.text_under() {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        };
        let screen = self.win.screen.as_ref();
        if let Some(screen) = screen.filter(|_| icon != self.win.icon) {
            screen.window.set_cursor(icon);
            self.win.icon = icon;
        }
    }

    /// The thumb under the mouse, if any, shows that it can be held.
    fn shape_thumb(&mut self) {
        let (x, y) = self.win.cursor;
        let on = self.win.grip.or_else(|| self.scene.thumb_at(x, y));
        let on = on.map(|(tag, _)| tag);
        if self.scene.grip != on {
            self.scene.grip = on;
            self.redraw();
        }
    }

    /// The app's own menu was asked for, on a view, at a point of the window.
    fn tell_menu(tag: i32, at: (f32, f32)) {
        Self::tell_at(tag, "topContextMenu", at, String::new());
    }

    fn tell_at(tag: i32, kind: &str, (x, y): (f32, f32), data: String) {
        dispatch(Event {
            tag,
            kind: kind.to_owned(),
            x: f64::from(x),
            y: f64::from(y),
            data,
        });
    }

    /// Tell JS of a wheel no view took.
    fn tell_wheel(&self, by: (f32, f32), keys: ModifiersState) {
        let (x, y) = self.win.cursor;
        let on = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        let data = serde_json::json!({
            "pageX": x, "pageY": y, "ctrlKey": keys.control_key(),
            "shiftKey": keys.shift_key(), "metaKey": keys.super_key(),
        });
        Self::tell_at(on, "topWheel", by, data.to_string());
    }

    /// Tell JS what files are dragged over, and of those dropped.
    fn attend_drag(&mut self, event_loop: &ActiveEventLoop) {
        if self.win.dragging.is_none() && self.win.dropped.is_empty() {
            return;
        }
        let screen = self.win.screen.as_ref();
        let at = screen.and_then(|screen| pointer::over(&screen.window));
        let (x, y) = at.map_or(self.win.cursor, |(x, y)| {
            let at = PhysicalPosition::new(x, y).to_logical::<f32>(self.scale());
            (at.x, at.y - self.top())
        });
        let over = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        if !self.win.dropped.is_empty() {
            self.win.dragging = None;
            let files = picker::given(std::mem::take(&mut self.win.dropped));
            Self::tell_at(over, "topDrop", (x, y), files.to_string());
            // Back to waiting as it did.
            return self.redraw();
        }
        if self.win.dragging != Some(over) {
            self.win.dragging = Some(over);
            Self::tell_at(over, "topDrag", (x, y), String::new());
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + DRAG_LOOK));
    }

    /// The right button went down: the menu of the field under the mouse, or
    /// the app's.
    fn right_click(&mut self) {
        self.keyed = false;
        self.drop_menu();
        self.win.untold = true;
        self.redraw();
        let (x, y) = self.win.cursor;
        let Some(tag) = self.field_under() else {
            let on = self.scene.path_at(x, y).last().copied();
            if !self.scene.menu_at(x, y) && self.open_page_menu((x, y)) {
                return;
            }
            return Self::tell_menu(on.unwrap_or(0), (x, y));
        };
        self.focus(Some(tag), false);
        let Some((within_x, within_y)) = self.scene.within(tag, x, y) else {
            return;
        };
        if let Some(field) = self.scene.field(tag) {
            field.right_click(within_x, within_y);
        }
        self.changed();
        self.open_menu((x, y), 0.0);
    }

    /// The menu key: the focused field's menu, under its caret, or the app's
    /// under what has the keyboard.
    fn menu_key(&mut self) {
        let Some(tag) = self.scene.focus else { return };
        let Some(place) = self.scene.place_of(tag) else {
            return;
        };
        let height = self.scene.views.get(&tag).map_or(0.0, |v| v.frame[3]);
        let Some(field) = self.scene.field(tag) else {
            let [x, y, ..] = shown_at(place, [0.0, height, 0.0, 0.0]);
            return Self::tell_menu(tag, (x, y));
        };
        field.settle();
        let [x, y, _, height] = shown_at(place, field.ime_area());
        self.changed();
        self.open_menu((x, y), height);
        if let Some(menu) = &mut self.win.menu {
            menu.end(false);
        }
    }

    /// The menu of the page's texts, when there is something to copy or a text
    /// to select there. False when there is not.
    fn open_page_menu(&mut self, at: (f32, f32)) -> bool {
        let copies = self.scene.has_picked();
        let on = self.text_under();
        let Some(window) = self.room().filter(|_| copies || on) else {
            return false;
        };
        let locale = sys_locale::get_locale().unwrap_or_default();
        let ink = self.scene.ink_near(at.0, at.1).unwrap_or(0xff00_0000);
        self.win.menu = Some(Menu::read(copies, ink, at, window, &locale));
        self.shape_cursor();
        true
    }

    /// Copy the page's selected texts, if any.
    fn copy_picked(&mut self) {
        if let Some(text) = self.scene.picked_text() {
            self.clipboard.write(text);
        }
    }

    /// The mouse is on a text a drag selects.
    fn text_under(&self) -> bool {
        let (x, y) = self.win.cursor;
        self.scene.on_text(x, y)
            && self.asked_under() & gesture::PRESS == 0
            && self.sweeps_from(x, y)
    }

    /// The gestures the app listens to under the mouse.
    fn asked_under(&self) -> u8 {
        let (x, y) = self.win.cursor;
        let on = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        gesture::with(|g| g.asked_at(on))
    }

    fn sweeps_from(&self, x: f32, y: f32) -> bool {
        let drags = self.asked_under() & (gesture::PAN | gesture::SWIPE) != 0;
        self.scene.selects_at(x, y, drags)
    }

    /// The mouse went down, not in a field: once to select from there, twice a
    /// word, three times a paragraph; with Shift, up to there.
    fn start_sweep(&mut self, clicks: u32) {
        let (x, y) = self.win.cursor;
        let pressed = self.asked_under() & (gesture::PRESS | gesture::LONG_PRESS) != 0;
        self.win.sweep = None;
        self.redraw();
        if !self.sweeps_from(x, y) {
            // A press on a control leaves the selection: it may be to copy it.
            if !pressed {
                self.scene.picked = None;
            }
            return;
        }
        let mut sweep = Sweep {
            from: (x, y),
            at: (x, y),
            unit: Unit::Character,
            begun: false,
        };
        let extends = self.modifiers.shift_key() && !pressed;
        if extends && self.scene.pick_to(x, y, Unit::Character) {
            sweep.begun = true;
        } else {
            // What is pressed twice is pressed twice.
            if !pressed && self.scene.on_text(x, y) {
                (sweep.unit, sweep.begun) = match clicks {
                    2 => (Unit::Word, true),
                    3 => (Unit::Paragraph, true),
                    _ => (Unit::Character, false),
                };
            }
            self.scene.pick(x, y, sweep.unit);
        }
        self.win.sweep = Some(sweep);
    }

    /// The mouse moved while it may select. True when it does.
    fn move_sweep(&mut self) -> bool {
        let (x, y) = self.win.cursor;
        let Some(sweep) = &mut self.win.sweep else {
            return false;
        };
        sweep.at = (x, y);
        let (from_x, from_y) = sweep.from;
        if !sweep.begun {
            if (x - from_x).hypot(y - from_y) <= SWEEP_SLOP {
                return false;
            }
            sweep.begun = true;
            // It is no press any more.
            self.win.mouse_down = false;
            self.win.down = None;
            self.win.clicked = None;
            self.touch(gesture::CANCEL);
            self.tell_states(false);
        }
        self.attend_sweep(0.0);
        self.redraw();
        true
    }

    /// Take the selection to the mouse, `dt` seconds after the last time: what
    /// is under it may have moved. True while it scrolls.
    fn attend_sweep(&mut self, dt: f32) -> bool {
        let Some(sweep) = self.win.sweep.as_ref().filter(|sweep| sweep.begun) else {
            return false;
        };
        let ((x, y), unit) = (sweep.at, sweep.unit);
        let scroll = self.scene.picked_in();
        let bounds = scroll.and_then(|tag| Some((tag, self.scene.bounds_of(tag)?)));
        let mut scrolls = false;
        if let Some((tag, bounds)) = bounds {
            let out = (y - bounds.y1 as f32).max(0.0) - (bounds.y0 as f32 - y).max(0.0);
            let speed = (out * SWEEP_SPEED).clamp(-SWEEP_FASTEST, SWEEP_FASTEST);
            scrolls = speed != 0.0 && self.scene.drag_scroll(tag, speed * dt);
        }
        self.scene.pick_to(x, y, unit);
        scrolls
    }

    fn open_menu(&mut self, at: (f32, f32), below: f32) {
        let Some(window) = self.room() else { return };
        let Some(tag) = self.scene.focus else { return };
        if let Some(field) = self.scene.field(tag) {
            let locale = sys_locale::get_locale().unwrap_or_default();
            let wrong = field.misspelt().map(|(_, word)| {
                let fixes = spell::fixes(&word);
                (word, fixes)
            });
            self.win.menu = Some(Menu::open(tag, field, at, below, window, &locale, wrong));
        }
        self.shape_cursor();
    }

    /// Close the menu, and do what it is on if `choose`.
    fn close_menu(&mut self, choose: bool) {
        let Some(menu) = self.win.menu.take() else {
            return;
        };
        self.drop_menu();
        if let Some(act) = menu.act().filter(|_| choose) {
            self.act(act, menu.tag);
        }
        self.shape_cursor();
        self.changed();
    }

    /// A key while the menu is open: it has the keyboard.
    fn menu_takes(&mut self, key: &Key) {
        let on_bar = self.on_bar().is_some();
        let Some(menu) = &mut self.win.menu else {
            return;
        };
        let Key::Named(key) = key else { return };
        match key {
            NamedKey::ArrowDown => menu.step(false),
            NamedKey::ArrowUp => menu.step(true),
            NamedKey::Home => menu.end(false),
            NamedKey::End => menu.end(true),
            NamedKey::ArrowRight => {
                if !menu.enter() && on_bar {
                    self.next_title(false);
                }
            }
            NamedKey::ArrowLeft => {
                if !menu.leave() && on_bar {
                    self.next_title(true);
                }
            }
            NamedKey::Enter | NamedKey::Space => match menu.act() {
                None => return,
                Some(Act::More) => {
                    menu.enter();
                }
                Some(_) => self.close_menu(true),
            },
            NamedKey::Escape if menu.leave() => {}
            NamedKey::Escape
            | NamedKey::Tab
            | NamedKey::ContextMenu
            | NamedKey::F10
            | NamedKey::Alt => self.close_menu(false),
            _ => return,
        }
        self.win.untold = true;
        self.redraw();
    }

    /// Space no longer holds anything down. Returns what it did.
    fn let_go(&mut self) -> Option<i32> {
        let held = self.win.held.take()?;
        self.set_pressed(held, false);
        self.redraw();
        Some(held)
    }

    /// Something was typed.
    fn typed(&mut self, input: Input) {
        self.keyed = true;
        self.win.queue.push_back(Typed {
            input,
            modifiers: self.modifiers,
        });
        self.take_typed();
    }

    /// What was typed, up to a key the app has to answer for.
    fn take_typed(&mut self) {
        while self.win.heard.is_none() {
            let Some(Typed { input, modifiers }) = self.win.queue.pop_front() else {
                return;
            };
            match input {
                Input::Key(event) => self.hear(event, modifiers),
                Input::Ime(event) => self.compose(event),
            }
        }
    }

    /// A key: a shortcut's, or first the app's, then what it does.
    fn hear(&mut self, event: KeyEvent, modifiers: ModifiersState) {
        if self.bar_takes(&event, modifiers) {
            return;
        }
        let pressed = event.state == ElementState::Pressed;
        let focus = self.scene.focus;
        let field = focus.and_then(|tag| self.scene.field(tag));
        let (in_field, multiline) = field
            .as_ref()
            .map_or((false, false), |f| (true, f.multiline));
        let value = field.map(|field| field.value());
        if self.win.menu.is_none() {
            if pressed && keyboard::take(&event, modifiers, in_field) {
                return;
            }
            let bar = self.bar.as_ref().filter(|_| pressed);
            if let Some(act) = bar.and_then(|bar| bar.typed(&event, modifiers, in_field)) {
                // Held down, it is asked for once.
                if !event.repeat {
                    self.act(act, None);
                    self.changed();
                }
                return;
            }
            // Enter held down sends a form, or presses a button, once.
            let enter = event.logical_key == Key::Named(NamedKey::Enter);
            if pressed && event.repeat && enter && focus.is_some() && !multiline {
                return;
            }
            if self.scene.hears_keys(focus) {
                let waits = pressed && keyboard::waits(&event.logical_key, in_field);
                if waits {
                    self.last_heard = self.last_heard.wrapping_add(1).max(1);
                }
                let id = if waits { self.last_heard } else { 0 };
                let data = keyboard::describe(&event, modifiers, id, value.as_deref());
                let kind = if pressed { "topKeyDown" } else { "topKeyUp" };
                let to = focus.or_else(|| self.scene.page()).unwrap_or(0);
                Self::tell(to, kind, data);
                if waits {
                    self.win.heard = Some(Heard {
                        id,
                        event,
                        modifiers,
                        focus,
                    });
                    return;
                }
            }
        }
        self.key(&event, modifiers);
    }

    fn answered(&mut self, id: i32, prevented: bool) {
        let Some(heard) = self.win.heard.take_if(|heard| heard.id == id) else {
            return;
        };
        // Not in what the app, or the mouse, gave the keyboard to since.
        if !prevented && self.scene.focus == heard.focus {
            self.key(&heard.event, heard.modifiers);
        }
        self.take_typed();
        self.redraw();
    }

    /// Give the keyboard to what the app wants, once it shows.
    fn focus_wanted(&mut self) {
        let Some((id, inside, since)) = &self.wanted else {
            return;
        };
        if since.elapsed() > FOCUS_WAIT {
            self.wanted = None;
            return;
        }
        let (id, inside, here) = (id.clone(), *inside, self.win.id);
        let ids: Vec<i32> = self.others.iter().map(|win| win.id).collect();
        // This window first.
        for window in std::iter::once(here).chain(ids) {
            self.enter(window);
            if let Some(tag) = self.scene.focusable_named(&id, inside) {
                self.wanted = None;
                self.focus(Some(tag), self.keyed);
                self.scene.reveal(tag);
                self.win.untold = true;
                self.redraw();
                break;
            }
        }
        self.enter(here);
    }

    /// Give the app the files pasted in a field.
    fn hand_pasted(&mut self, tag: i32) {
        let tell = move |paths| {
            let files = picker::given(paths);
            Self::tell_at(tag, "topPaste", (0.0, 0.0), files.to_string());
        };
        match self.clipboard.pasted.take() {
            None => {}
            Some(Pasted::Files(paths)) => tell(paths),
            // A large one takes a while to write.
            Some(Pasted::Image(image)) => {
                std::thread::spawn(move || match pasted::write(&image) {
                    Ok(path) => tell(vec![path]),
                    Err(error) => eprintln!("pasting an image failed: {error}"),
                });
            }
        }
    }

    /// What a key does.
    fn key(&mut self, event: &KeyEvent, modifiers: ModifiersState) {
        let space = event.logical_key == Key::Named(NamedKey::Space);
        if event.state != ElementState::Pressed {
            if let Some(held) = self.win.held.filter(|_| space) {
                self.let_go();
                self.press(held);
            }
            return;
        }
        if self.win.menu.is_some() {
            return self.menu_takes(&event.logical_key);
        }
        let shift_f10 = event.logical_key == Key::Named(NamedKey::F10) && modifiers.shift_key();
        if event.logical_key == Key::Named(NamedKey::ContextMenu) || shift_f10 {
            return self.menu_key();
        }
        let command = modifiers.control_key() || modifiers.alt_key() || modifiers.super_key();
        if event.logical_key == Key::Named(NamedKey::Tab) && !command {
            return self.tab(modifiers.shift_key());
        }
        let focus = self.scene.focus;
        let field = focus.and_then(|tag| self.scene.field(tag));
        let Some(field) = field else {
            let ours = if cfg!(target_os = "macos") {
                modifiers.super_key()
            } else {
                modifiers.control_key() && !modifiers.alt_key()
            };
            if let (true, Key::Character(letter)) = (ours, &event.logical_key) {
                match letter.to_lowercase().as_str() {
                    "c" => self.copy_picked(),
                    "a" => {
                        self.scene.pick_all();
                        self.redraw();
                    }
                    _ => {}
                }
            }
            if !command {
                self.command(&event.logical_key, modifiers.shift_key(), event.repeat);
            }
            return;
        };
        let pressed = field.key(
            &event.logical_key,
            event.text.as_deref(),
            modifiers,
            &mut self.clipboard,
        );
        if let Some(tag) = focus {
            self.hand_pasted(tag);
        }
        match pressed {
            Pressed::Ignored => {}
            Pressed::Done => self.changed(),
            // The app has heard the key, if it listens.
            Pressed::Submit => {}
        }
    }

    /// A key while no field has the keyboard: it presses what does, or
    /// scrolls.
    fn command(&mut self, key: &Key, back: bool, repeat: bool) {
        let Key::Named(key) = key else { return };
        if let Some(next) = self.scene.along_toolbar(*key) {
            return self.go_to(next);
        }
        // It may have been disabled or covered since it got the keyboard.
        let on = self.scene.focus.filter(|focus| {
            let says = self.scene.views.get(focus).and_then(|v| v.says.as_ref());
            says.is_some_and(|says| says.press) && self.scene.reachable().contains(focus)
        });
        let (pages, by) = match (key, on) {
            (NamedKey::Enter, Some(tag)) => {
                if !repeat {
                    self.scene.ring = true;
                    self.press(tag);
                    self.redraw();
                }
                return;
            }
            (NamedKey::Space, Some(tag)) => {
                if !repeat {
                    self.scene.ring = true;
                    self.win.held = Some(tag);
                    self.set_pressed(tag, true);
                    self.redraw();
                }
                return;
            }
            (NamedKey::Space, None) if back => (-PAGE, 0.0),
            (NamedKey::PageUp, _) => (-PAGE, 0.0),
            (NamedKey::Space | NamedKey::PageDown, _) => (PAGE, 0.0),
            (NamedKey::ArrowUp, _) => (0.0, -NOTCH),
            (NamedKey::ArrowDown, _) => (0.0, NOTCH),
            (NamedKey::Home, _) => (0.0, f32::MIN),
            (NamedKey::End, _) => (0.0, f32::MAX),
            _ => return,
        };
        if let Some(tag) = self.scene.scroll_view() {
            self.scene.glide_by(tag, pages, by);
            self.redraw();
        }
    }

    /// The next thing the keyboard can go to, or the previous one; a field
    /// with its text selected.
    fn tab(&mut self, back: bool) {
        if let Some(next) = self.scene.after_focus(back) {
            self.go_to(next);
        }
    }

    fn go_to(&mut self, tag: i32) {
        self.focus(Some(tag), true);
        if let Some(field) = self.scene.field(tag).filter(|field| !field.multiline) {
            field.select_all();
        }
        self.scene.reveal(tag);
        self.win.untold = true;
        self.redraw();
    }

    /// What a screen reader's user asks for.
    fn asked(&mut self, request: ActionRequest) {
        if let Some(menu) = &mut self.win.menu {
            if let Some(index) = access::menu_item_of(request.target_node, menu) {
                if menu.choose_of_all(index) && request.action == Action::Click && !menu.enter() {
                    self.close_menu(true);
                }
                self.win.untold = true;
                return self.redraw();
            }
        }
        if let Some(at) = access::title_of(request.target_node) {
            if request.action == Action::Click {
                self.open_title(at);
            }
            return;
        }
        let Some((tag, line)) = access::view_of(request.target_node) else {
            return;
        };
        self.win.untold = true;
        match (request.action, request.data) {
            (Action::ScrollIntoView, _) => self.scene.reveal(tag),
            (Action::ScrollDown, _) => self.scene.glide_by(tag, PAGE, 0.0),
            (Action::ScrollUp, _) => self.scene.glide_by(tag, -PAGE, 0.0),
            (Action::Blur, _) => self.focus(None, false),
            // The rest is for what can be used.
            _ if !self.scene.focusable(tag) => {}
            (Action::Focus, _) if line.is_none() => self.go_to(tag),
            (Action::Click, _) => self.press(tag),
            (action, Some(data)) => self.edit(tag, action, data),
            _ => {}
        }
    }

    fn edit(&mut self, tag: i32, action: Action, data: ActionData) {
        let Some(field) = self.scene.field(tag) else {
            return;
        };
        match (action, data) {
            (Action::SetValue, ActionData::Value(text)) => {
                field.select_all();
                field.insert(&text);
            }
            (Action::ReplaceSelectedText, ActionData::Value(text)) => field.insert(&text),
            (Action::SetTextSelection, ActionData::SetTextSelection(selection)) => {
                let lines = field.lines();
                let byte = |at: accesskit::TextPosition| {
                    let (of, line) = access::view_of(at.node)?;
                    let line = lines.get(line?).filter(|_| of == tag)?;
                    Some(line.byte_at(at.character_index))
                };
                if let (Some(anchor), Some(focus)) = (byte(selection.anchor), byte(selection.focus))
                {
                    field.select(anchor, focus);
                }
            }
            _ => return,
        }
        // JS hears of it even when the keyboard is elsewhere.
        if let Some(text) = self.scene.field(tag).and_then(|f| f.take_change()) {
            Self::tell(tag, "topChange", text);
        }
        self.changed();
    }

    fn compose(&mut self, event: Ime) {
        // The menu has the keyboard.
        if self.win.menu.is_some() {
            return;
        }
        let Some(field) = self.scene.focus.and_then(|tag| self.scene.field(tag)) else {
            return;
        };
        match event {
            Ime::Enabled => return,
            Ime::Preedit(text, cursor) => field.compose(&text, cursor),
            Ime::Commit(text) => {
                field.compose("", None);
                field.insert(&text);
            }
            Ime::Disabled => field.compose("", None),
        }
        self.changed();
    }

    /// The field under the mouse.
    fn field_under(&mut self) -> Option<i32> {
        let (x, y) = self.win.cursor;
        let tag = *self.scene.path_at(x, y).last()?;
        self.scene.field(tag)?.editable.then_some(tag)
    }

    /// The mouse went down. True when a field took it.
    fn click(&mut self) -> bool {
        self.keyed = false;
        self.wanted = None;
        let field = self.field_under();
        let (x, y) = self.win.cursor;
        self.focus(field.or_else(|| self.scene.focusable_at(x, y)), false);
        self.win.selecting = field;
        let (within, apart) = DOUBLE_CLICK;
        let clicks = match self.win.clicked {
            Some((when, at, clicks))
                if when.elapsed() < within && (at.0 - x).hypot(at.1 - y) < apart =>
            {
                clicks % 3 + 1
            }
            _ => 1,
        };
        self.win.clicked = Some((Instant::now(), (x, y), clicks));
        let Some((tag, at)) = field.and_then(|tag| Some((tag, self.scene.within(tag, x, y)?)))
        else {
            self.start_sweep(clicks);
            return false;
        };
        let shift = self.modifiers.shift_key();
        if let Some(field) = self.scene.field(tag) {
            field.click(at.0, at.1, clicks, shift);
        }
        self.changed();
        true
    }

    fn drag(&mut self, tag: i32) {
        let (x, y) = self.win.cursor;
        if let Some((x, y)) = self.scene.within(tag, x, y) {
            if let Some(field) = self.scene.field(tag) {
                field.drag(x, y);
            }
            self.changed();
        }
    }

    /// Before a frame: the caret as it blinks, the IME on for the fields
    /// that take one, its window beside the text.
    fn attend_field(&mut self, event_loop: &ActiveEventLoop) {
        let focus = self.scene.focus;
        let editable = focus.and_then(|tag| Some(self.scene.field(tag)?.editable));
        if editable == Some(false) {
            self.focus(None, false);
        }
        // Its field went, or was disabled.
        let of_field = self
            .win
            .menu
            .as_ref()
            .is_some_and(|menu| menu.tag.is_some());
        if of_field && editable != Some(true) {
            self.drop_menu();
        }
        if let (true, Some(tag)) = (self.win.active, focus) {
            if let Some(text) = self.scene.field(tag).and_then(Field::take_unchecked) {
                spell::check(tag, text);
            }
        }
        let blinks = self.blink.elapsed().as_millis() / BLINK.as_millis();
        self.scene.caret = self.win.active && blinks.is_multiple_of(2);
        // The window with the keyboard says when to wake.
        if !self.win.active && self.others.iter().any(|win| win.active) {
            return;
        }
        event_loop.set_control_flow(if editable == Some(true) && self.win.active {
            ControlFlow::WaitUntil(self.blink + BLINK * (blinks as u32 + 1))
        } else {
            ControlFlow::Wait
        });

        let mut area = None;
        if let Some(tag) = self.scene.focus {
            let place = self.scene.place_of(tag);
            let size = self.scene.views.get(&tag).map(|view| view.frame);
            if let (Some(place), Some([_, _, w, h]), Some(field)) =
                (place, size, self.scene.field(tag))
            {
                if !field.is_secret() {
                    field.arrange(w, h);
                    area = Some(shown_at(place, field.ime_area()));
                }
            }
        }
        let top = self.top();
        let Some(screen) = &self.win.screen else {
            return;
        };
        if self.win.ime != area.is_some() {
            self.win.ime = area.is_some();
            screen.window.set_ime_allowed(self.win.ime);
        }
        if let Some(area) = area.filter(|area| *area != self.win.ime_area) {
            self.win.ime_area = area;
            let [x, mut y, w, h] = area;
            y += top;
            if below_the_point(event_loop) {
                y += h;
            }
            screen
                .window
                .set_ime_cursor_area(LogicalPosition::new(x, y), LogicalSize::new(w, h));
        }
    }

    /// What JS posted. False when the app is closing.
    fn take_posts(&mut self, event_loop: &ActiveEventLoop) -> bool {
        // Before the queue is read: what comes later wakes the loop again.
        AWAKE.store(false, Ordering::Release);
        let posts = std::mem::take(&mut *lock(&POSTS));
        for post in posts {
            match post {
                Post::Ops(ops) => {
                    self.win.untold = true;
                    let mut kept = Vec::new();
                    for other in &mut self.others {
                        other.untold = true;
                        kept.push(&mut other.sight);
                    }
                    if self.scene.apply_for(&ops, &mut kept).is_err() {
                        self.fail(event_loop, "unreadable mount operations".to_owned());
                        return false;
                    }
                    self.in_each(|app| {
                        if let Some(tag) = app.scene.back.take() {
                            app.focus(Some(tag), app.keyed);
                        }
                    });
                }
                Post::Scroll { tag, by, to_end } => self.scene.scroll_by(tag, by, to_end),
                Post::ScrollTo { tag, y, smooth } => self.scene.scroll_to(tag, y, smooth),
                Post::Image { key, image } => self.scene.images.loaded(&key, image),
                Post::Listened => self.in_each(|app| app.win.untold = true),
                Post::Asked(window, request) => {
                    let here = self.win.id;
                    if self.enter(window) {
                        self.asked(request);
                    }
                    self.enter(here);
                }
                Post::Cursor(shape) => {
                    self.shape = shape;
                    let here = self.win.id;
                    self.enter(self.mouse);
                    self.shape_cursor();
                    self.enter(here);
                }
                Post::KeyAnswer { id, prevented } => {
                    self.in_each(|app| app.answered(id, prevented));
                }
                Post::Focus {
                    id: Some(id),
                    inside,
                } => self.wanted = Some((id, inside, Instant::now())),
                Post::Focus { id: None, .. } => {
                    self.wanted = None;
                    let here = self.win.id;
                    self.enter(self.keyboard);
                    self.focus(None, false);
                    self.enter(here);
                }
                Post::Dialog(dialog) => {
                    let here = self.win.id;
                    self.enter(self.keyboard);
                    let window = self.win.screen.as_ref().map(|screen| &*screen.window);
                    dialog.show(window, &self.options.title);
                    self.enter(here);
                }
                Post::Open(asked) => self.open_other(event_loop, asked),
                Post::Close(0) => {
                    let here = self.win.id;
                    self.enter(0);
                    if self.win.screen.is_some() {
                        self.asked_to_close(event_loop);
                    }
                    self.enter(here);
                }
                Post::Close(id) => {
                    let mut all = self.others.iter().chain([&self.win]);
                    let win = all.find(|win| win.id == id);
                    if let Some(win) = win {
                        win.keep_place();
                    }
                    if let Some(screen) = win.and_then(|win| win.screen.as_ref()) {
                        screen.window.set_visible(false);
                        self.closing.push(id);
                    }
                }
                Post::Raise(id) => {
                    if id == 0 {
                        self.unhide(event_loop);
                    }
                    let mut all = self.others.iter().chain([&self.win]);
                    let win = all.find(|win| win.id == id);
                    if let Some(screen) = win.and_then(|win| win.screen.as_ref()) {
                        screen.window.set_minimized(false);
                        screen.window.focus_window();
                    }
                }
                Post::Title(id, title) => {
                    let here = self.win.id;
                    if self.enter(id) {
                        if let Some(screen) = &self.win.screen {
                            screen.window.set_title(&title);
                        }
                        self.win.title = title;
                        self.win.untold = true;
                    }
                    self.enter(here);
                }
                Post::Least(id, (width, height)) => {
                    let mut all = self.others.iter_mut().chain([&mut self.win]);
                    if let Some(win) = all.find(|win| win.id == id) {
                        win.least = (width, height);
                        if let Some(screen) = &win.screen {
                            let least = LogicalSize::new(width, height);
                            screen.window.set_min_inner_size(Some(least));
                        }
                    }
                }
                Post::Do(id, deed) => {
                    let here = self.win.id;
                    if self.enter(id) {
                        self.do_with(deed);
                    }
                    self.enter(here);
                }
                Post::Spelled(found) => {
                    if let Some(field) = self.scene.field(found.tag) {
                        field.checked(found.text, found.wrong, found.more);
                    }
                }
                Post::MenuBar(said) => self.set_bar(&said),
                Post::Tray(look) => {
                    let gone = look.is_none();
                    self.tray.show(look);
                    // Nothing else opens it.
                    if gone && self.hidden() {
                        self.unhide(event_loop);
                    }
                }
                Post::Chosen(act) => {
                    let here = self.win.id;
                    self.enter(self.keyboard);
                    self.act(act, None);
                    self.changed();
                    self.enter(here);
                }
                Post::Clipboard { write, settle } => settle(self.clipboard.answer(write)),
                Post::Quit(code) => {
                    self.report.code = code;
                    event_loop.exit();
                    return false;
                }
            }
            // Before the key that comes next.
            self.focus_wanted();
        }
        true
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let began = Instant::now();
        if !self.take_posts(event_loop) {
            return;
        }
        self.attend_field(event_loop);
        if JS_FRAME.swap(false, Ordering::AcqRel) {
            js::frame();
        }
        let interval = self.last_frame.map(ms_since);
        let benching = self.bench_step();
        let now = self.now_ns();
        let dt = interval.map_or(1.0 / 60.0, |ms| (ms / 1e3).min(0.05)) as f32;
        let gliding = self.scene.glide(dt) | self.attend_sweep(dt);
        let offsets = self.scene.offsets();
        for (tag, y) in &offsets {
            if !self.offsets.contains(&(*tag, *y)) {
                self.win.untold = true;
                dispatch(Event {
                    tag: *tag,
                    kind: "topScroll".to_owned(),
                    x: 0.0,
                    y: f64::from(*y),
                    data: if self.scene.scrolled_by_user(*tag) {
                        "user".to_owned()
                    } else {
                        String::new()
                    },
                });
            }
        }
        self.tell_states(false);
        let mut commands = Vec::new();
        gesture::with(|g| g.tick(now, &mut commands));
        self.obey(&commands);
        let mut values = Vec::new();
        let animating = motion::with(|m| m.tick(now, &offsets, &mut values));
        self.offsets = offsets;
        let mut r = Reader::new(&values);
        while let (Some(tag), Some(prop), Some(value)) = (r.i32(), r.u8(), r.f32()) {
            self.scene.animate(tag, prop, value);
        }

        self.win.untold |= self.scene.play(self.started.elapsed().as_secs_f64());

        let (scale, top) = (self.scale(), self.top());
        let (Some(gpu), Some(screen)) = (&mut self.gpu, &mut self.win.screen) else {
            return;
        };
        let config = &screen.surface.config;
        let (width, height) = (f64::from(config.width), f64::from(config.height));
        let from = paint::from_top(scale, top);
        paint::paint(&mut self.scene, &mut self.canvas, from, width, height);
        if let Some(bar) = self.bar.as_ref().filter(|_| top > 0.0) {
            paint::paint_bar(bar, &mut self.canvas, from, width / scale);
        }
        for menu in self.win.menu.iter().flat_map(Menu::open_ones) {
            paint::paint_menu(menu, &mut self.canvas, from);
        }
        let waited = match gpu.present(screen, &self.canvas) {
            Ok(waited) => waited,
            Err(failure) => return self.fail(event_loop, failure),
        };
        // Another window's last frame may be the one that lacked room.
        if self.gpu.as_mut().is_some_and(|gpu| gpu.room.lacked()) {
            for other in &self.others {
                other.redraw();
            }
        }
        if self.report.first_frame.is_none() && self.scene.root.is_some() && waited.is_some() {
            self.report.first_frame = Some(Instant::now());
        }
        if let (true, Some(interval), Some(waited)) = (benching, interval, waited) {
            self.report.intervals.push(interval);
            self.report.busy.push(ms_since(began) - waited);
        }
        // A held press is ticked until it is a long press.
        let moving = gliding
            || animating
            || self.scene.plays()
            || self.win.mouse_down
            || self.options.bench_frames > 0
            || self.fresh.is_some_and(|since| since.elapsed() < SETTLING);
        self.last_frame = moving.then_some(began);
        let again = match &mut self.gpu {
            Some(gpu) if !moving => gpu.settle(),
            _ => Ok(false),
        };
        match again {
            Ok(again) if moving || again => self.redraw(),
            Ok(_) => {}
            Err(failure) => return self.fail(event_loop, failure),
        }
        self.tell_reader(moving);
        if self.bench_left == Some(0) {
            self.report.memory = (memory::rss_mb(), memory::pss_mb());
            event_loop.exit();
        }
    }

    /// After a frame: what changed, to the screen reader if there is one.
    fn tell_reader(&mut self, moving: bool) {
        if !self.win.untold || (moving && self.win.told.elapsed() < ACCESS_EVERY) {
            return;
        }
        self.win.untold = false;
        self.win.told = Instant::now();
        let (scale, top) = (self.scale(), self.top());
        let bar = self.bar.as_ref().filter(|_| top > 0.0);
        let title = &self.win.title;
        if let Some(screen) = &mut self.win.screen {
            let (scene, menu) = (&mut self.scene, self.win.menu.as_ref());
            let place = paint::from_top(scale, top);
            screen
                .access
                .update_if_active(|| access::tree(scene, menu, bar, title, place));
        }
    }

    /// Benchmark: scroll the first scroll view up and down, 30 dp a frame,
    /// a second after the first views showed. True on a frame to measure.
    fn bench_step(&mut self) -> bool {
        let ready = self
            .report
            .first_frame
            .is_some_and(|at| at.elapsed().as_secs() >= 1);
        if self.options.bench_frames == 0 || !ready || self.win.id != 0 {
            return false;
        }
        let left = self.bench_left.unwrap_or(self.options.bench_frames);
        self.bench_left = Some(left.saturating_sub(1));
        let scroll = self
            .scene
            .views
            .iter()
            .find(|(_, view)| view.kind == Kind::Scroll)
            .map(|(tag, view)| (*tag, view.scroll));
        if let Some((tag, offset)) = scroll {
            if offset <= 0.0 {
                self.bench_down = true;
            } else if offset >= self.scene.scroll_range(tag) {
                self.bench_down = false;
            }
            let by = if self.bench_down { 30.0 } else { -30.0 };
            self.scene.scroll_by(tag, by, false);
        }
        true
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_none() && self.boot.is_none() && !self.asleep {
            self.open_own(event_loop);
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let (Some(boot), StartCause::ResumeTimeReached { .. }) = (&self.boot, cause) {
            return boot.window.request_redraw();
        }
        // The caret blinks.
        if let StartCause::ResumeTimeReached { .. } = cause {
            let mut others = self.others.iter();
            others.find(|win| win.active).unwrap_or(&self.win).redraw();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, (): ()) {
        self.boot(event_loop);
        // No frame may come to take them.
        if self.hidden() && !self.take_posts(event_loop) {
            return;
        }
        self.redraw_all();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.close_others(event_loop);
        self.wake(event_loop);
        self.in_each(|app| app.attend_drag(event_loop));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.boot.is_some() {
            return self.booting(event_loop, event);
        }
        let is = |win: &Win| win.screen.as_ref().is_some_and(|s| s.window.id() == id);
        if !is(&self.win) {
            let Some(index) = self.others.iter().position(is) else {
                return;
            };
            self.enter_other(index);
        }
        if let Some(screen) = &mut self.win.screen {
            screen.access.process_event(&screen.window, &event);
        }
        match event {
            WindowEvent::CloseRequested => self.asked_to_close(event_loop),
            WindowEvent::RedrawRequested => self.frame(event_loop),
            WindowEvent::Resized(size) => {
                self.win.note_place();
                self.tell_maximized(false);
                self.resized(size);
            }
            WindowEvent::Moved(_) => self.win.note_place(),
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(size) = self.win.screen.as_ref().map(|s| s.window.inner_size()) {
                    self.resized(size);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.to_logical::<f32>(self.scale());
                self.win.cursor = (at.x, at.y - self.top());
                self.mouse = self.win.id;
                if self.haul() {
                    return;
                }
                if let Some(tag) = self.win.selecting {
                    return self.drag(tag);
                }
                if let Some((tag, grab)) = self.win.grip {
                    let (x, y) = self.win.cursor;
                    self.scene.drag_thumb(tag, grab, x, y);
                    return self.redraw();
                }
                let title = self.title_under();
                if let Some(bar) = self.bar.as_mut().filter(|bar| bar.over != title) {
                    bar.over = title;
                    self.redraw();
                }
                if let (Some(to), Some(open)) = (title, self.on_bar()) {
                    if to != open {
                        self.open_title(to);
                    }
                }
                let (x, y) = self.win.cursor;
                if let Some(menu) = &mut self.win.menu {
                    if menu.point(x, y) {
                        self.win.untold = true;
                        self.redraw();
                    }
                    return;
                }
                if self.move_sweep() {
                    return;
                }
                if !self.win.mouse_down {
                    self.shape_thumb();
                }
                self.shape_cursor();
                self.tell_states(true);
                if self.win.mouse_down {
                    self.touch(gesture::MOVE);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.win.cursor = AWAY;
                self.shape_thumb();
                if let Some(bar) = &mut self.bar {
                    if bar.over.take().is_some() {
                        self.win.redraw();
                    }
                }
                self.tell_states(true);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                // Not in the middle of what the left one does.
                let above = self.win.cursor.1 < 0.0;
                let busy = self.win.selecting.is_some()
                    || self.win.sweep.is_some()
                    || self.win.grip.is_some();
                if !busy && !above && !self.win.mouse_down {
                    self.tell_down();
                    self.right_click();
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let down = state == ElementState::Pressed;
                self.alt = false;
                if let Some(menu) = &self.win.menu {
                    let on_menu = menu.holds(self.win.cursor.0, self.win.cursor.1);
                    let on_title = self.title_under();
                    match menu.act() {
                        // It opened when the mouse came on it.
                        Some(Act::More) if on_menu => {}
                        act if on_menu => {
                            if !down && act.is_some() {
                                self.close_menu(true);
                            }
                        }
                        // The press that opened it ends there.
                        _ if !down && on_title.is_some() => {}
                        _ => self.close_menu(false),
                    }
                    return;
                }
                if self.win.holds.take().is_some() {
                    return;
                }
                if down && self.hold() {
                    self.win.clicked = None;
                    return;
                }
                if self.win.cursor.1 < 0.0 && down {
                    if let Some(title) = self.title_under() {
                        self.tell_down();
                        self.open_title(title);
                    }
                    return;
                }
                let (x, y) = self.win.cursor;
                // Neither what is under the thumb nor the keyboard hears of it.
                let held = self.win.grip.take().is_some();
                if down {
                    self.win.grip = self.scene.thumb_at(x, y);
                }
                if held || self.win.grip.is_some() {
                    self.win.clicked = None;
                    self.shape_thumb();
                    self.shape_cursor();
                    return;
                }
                self.win.down = (down && !self.scene.disabled_at(x, y))
                    .then(|| self.scene.path_at(x, y).last().copied())
                    .flatten();
                self.redraw();
                if down {
                    self.tell_down();
                }
                let on_field = if down {
                    self.click()
                } else {
                    let field = self.win.selecting.take();
                    // As a browser: only a press that ends where it began.
                    if let Some(tag) = field.filter(|tag| self.field_under() == Some(*tag)) {
                        self.press(tag);
                    }
                    field.is_some()
                };
                if on_field {
                    return;
                }
                if !down && self.win.sweep.take().is_some_and(|sweep| sweep.begun) {
                    self.shape_cursor();
                    self.tell_states(true);
                }
                self.win.mouse_down = down;
                self.touch(if self.win.mouse_down {
                    gesture::DOWN
                } else {
                    gesture::UP
                });
            }
            WindowEvent::Focused(active) => {
                self.win.active = active;
                self.alt = false;
                // The session may end without a word.
                if !active {
                    self.win.keep_place();
                }
                if active {
                    self.keyboard = self.win.id;
                    if let Some(root) = self.scene.root {
                        // What the app opens from now on opens there.
                        Self::tell(root, "topWindow", String::new());
                    }
                    self.tell_states(false);
                }
                self.blink = Instant::now();
                self.redraw();
                if !active {
                    self.drop_menu();
                    self.win.down = None;
                    self.win.untold = true;
                    self.let_go();
                    self.win.selecting = None;
                    self.win.grip = None;
                    self.win.sweep = None;
                    self.win.holds = None;
                    if std::mem::take(&mut self.win.mouse_down) {
                        self.touch(gesture::CANCEL);
                    }
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            // On what the app has answered so far: a field it cleared is empty
            // before the next letter, even when frames are late.
            WindowEvent::KeyboardInput { event, .. } => {
                if self.take_posts(event_loop) {
                    self.redraw();
                    self.typed(Input::Key(event));
                }
            }
            WindowEvent::Ime(event) => {
                if self.take_posts(event_loop) {
                    self.redraw();
                    self.typed(Input::Ime(event));
                }
            }
            WindowEvent::HoveredFile(_) => {
                self.win.dragging.get_or_insert(0);
            }
            WindowEvent::HoveredFileCancelled => {
                if self.win.dragging.take().is_some() {
                    Self::tell(0, "topDrag", String::new());
                    self.redraw();
                }
            }
            // One event a file: told together, before the loop waits.
            WindowEvent::DroppedFile(path) => self.win.dropped.push(path),
            // macOS: two fingers apart, told as browsers do, a wheel with Ctrl.
            WindowEvent::PinchGesture { delta, .. } => {
                let dy = -(1.0 + delta).max(0.1).log2() * 50.0;
                self.tell_wheel((0.0, dy as f32), ModifiersState::CONTROL);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.close_menu(false);
                let (mut dx, mut dy, smooth) = match delta {
                    MouseScrollDelta::LineDelta(across, down) => {
                        (-across * NOTCH, -down * NOTCH, true)
                    }
                    MouseScrollDelta::PixelDelta(PhysicalPosition { x, y }) => {
                        let scale = self.scale();
                        (-(x / scale) as f32, -(y / scale) as f32, false)
                    }
                };
                // As in a browser, a mouse's one wheel goes sideways with Shift.
                if smooth && self.modifiers.shift_key() && dx == 0.0 {
                    (dx, dy) = (dy, 0.0);
                }
                let (x, y) = self.win.cursor;
                // No view scrolls sideways, and with Ctrl the wheel zooms: the
                // app is told, as of what scrolls nothing.
                let zooms = self.modifiers.control_key() || self.modifiers.super_key();
                if dx.abs() > dy.abs() || zooms || !self.scene.wheel(x, y, dy, smooth) {
                    return self.tell_wheel((dx, dy), self.modifiers);
                }
                self.redraw();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edges_of_a_window_without_a_frame_resize_it() {
        let at = |x, y| edge_at((x, y), (400.0, 300.0));
        assert_eq!(at(200.0, 150.0), None);
        assert_eq!(at(1.0, 150.0), Some(ResizeDirection::West));
        assert_eq!(at(399.0, 150.0), Some(ResizeDirection::East));
        assert_eq!(at(200.0, 2.0), Some(ResizeDirection::North));
        assert_eq!(at(200.0, 299.0), Some(ResizeDirection::South));
        // A corner is wider than an edge is thick.
        assert_eq!(at(10.0, 1.0), Some(ResizeDirection::NorthWest));
        assert_eq!(at(399.0, 290.0), Some(ResizeDirection::SouthEast));
        assert_eq!(at(10.0, 10.0), None);
        assert_eq!(edge_at(AWAY, (400.0, 300.0)), None);
    }
}
