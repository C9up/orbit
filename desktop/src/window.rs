//! The window: winit's loop on the process's main thread, the GPU surface,
//! the mouse. JS runs on another thread and only ever posts here.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use accesskit::{Action, ActionData, ActionRequest, TreeUpdate};
use orbit_host::{gesture, motion};
use serde_json::Value;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::color::palette::css::WHITE;
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture, PresentMode};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

use crate::access;
use crate::field::{Clipboard, Command, Pressed};
use crate::images::{Decoded, Key as ImageKey};
use crate::js;
use crate::keyboard;
use crate::memory;
use crate::menu::Menu;
use crate::modules::{Answer, Failure, Settle};
use crate::paint;
use crate::pasted;
use crate::picker::{self, Dialog};
use crate::pointer;
use crate::room::{Outcome, Room};
use crate::scene::{Kind, Reader, Scene};
use crate::selection::Unit;

/// How far one wheel notch scrolls, in dp (what Chromium does on Linux).
const NOTCH: f32 = 53.0;
/// What Page Down keeps of the page: a tenth of it.
const PAGE: f32 = 0.9;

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
    /// A screen reader listens from now on, or what its user asks for.
    Listened,
    Asked(ActionRequest),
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
    /// Scroll for this many frames, then close and report (0: a normal run).
    pub bench_frames: usize,
    /// Present without waiting for the screen.
    pub uncapped: bool,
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

struct Gpu {
    window: Arc<Window>,
    context: RenderContext,
    surface: RenderSurface<'static>,
    renderer: Renderer,
    room: Room,
    access: accesskit_winit::Adapter,
    /// The target's texture has never been drawn on: it is new, or resized.
    blank: bool,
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

/// accesskit calls these from the threads of its own.
struct Access;

impl accesskit::ActivationHandler for Access {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        post(Post::Listened);
        None
    }
}

impl accesskit::ActionHandler for Access {
    fn do_action(&mut self, request: ActionRequest) {
        post(Post::Asked(request));
    }
}

impl accesskit::DeactivationHandler for Access {
    fn deactivate_accessibility(&mut self) {}
}

struct App {
    options: Options,
    gpu: Option<Gpu>,
    scene: Scene,
    canvas: vello::Scene,
    started: Instant,
    last_frame: Option<Instant>,
    cursor: (f32, f32),
    mouse_down: bool,
    pressed: Option<i32>,
    /// The field the mouse went down in: dragging selects its text.
    selecting: Option<i32>,
    /// The mouse went down where dragging it selects the page's texts.
    sweep: Option<Sweep>,
    /// The deepest view under the mouse, as JS knows it; 0 for none.
    over: i32,
    /// The shape the app gives the mouse there.
    shape: Option<CursorIcon>,
    /// The deepest view the left button holds down.
    down: Option<i32>,
    /// The view held down and the one with the keyboard, and whether it shows,
    /// as JS knows them.
    told_down: i32,
    told_focus: (i32, bool),
    /// Files are dragged over the window: over what, as last told.
    dragging: Option<i32>,
    dropped: Vec<PathBuf>,
    /// The menu of the focused field, while it is open.
    menu: Option<Menu>,
    /// The last click, and how many there were in a row.
    clicked: Option<(Instant, (f32, f32), u32)>,
    modifiers: ModifiersState,
    heard: Option<Heard>,
    last_heard: i32,
    /// Typed while the app hears of a key: taken after it, in order.
    queue: VecDeque<Typed>,
    /// The keyboard was used last, not the mouse.
    keyed: bool,
    /// What the app gives the keyboard to once it shows, and since when.
    wanted: Option<(String, bool, Instant)>,
    /// What Space holds down, pressed when it is released.
    held: Option<i32>,
    /// Something a screen reader has not been told, and when it last was.
    untold: bool,
    told: Instant,
    clipboard: SystemClipboard,
    /// The window has the keyboard.
    active: bool,
    /// The caret's blinking starts over when the text or the focus changes.
    blink: Instant,
    icon: CursorIcon,
    ime: bool,
    ime_area: [f32; 4],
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
    gesture::with(|g| g.mouse = true);
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    PROXY
        .set(event_loop.create_proxy())
        .map_err(|_| "a window is already open".to_owned())?;
    let mut app = App {
        options,
        gpu: None,
        scene: Scene::default(),
        canvas: vello::Scene::new(),
        started: Instant::now(),
        last_frame: None,
        cursor: (-1.0, -1.0),
        mouse_down: false,
        pressed: None,
        selecting: None,
        sweep: None,
        over: 0,
        shape: None,
        down: None,
        told_down: 0,
        told_focus: (0, false),
        dragging: None,
        dropped: Vec::new(),
        menu: None,
        clicked: None,
        modifiers: ModifiersState::empty(),
        heard: None,
        last_heard: 0,
        queue: VecDeque::new(),
        keyed: false,
        wanted: None,
        held: None,
        untold: true,
        told: Instant::now(),
        clipboard: SystemClipboard::default(),
        active: true,
        blink: Instant::now(),
        icon: CursorIcon::Default,
        ime: false,
        ime_area: [0.0; 4],
        offsets: Vec::new(),
        bench_left: None,
        bench_down: true,
        report: Report::default(),
        failure: None,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    match app.failure {
        Some(failure) => Err(failure),
        None => Ok(app.report),
    }
}

impl Gpu {
    fn open(event_loop: &ActiveEventLoop, options: &Options) -> Result<(Gpu, String), String> {
        let attributes = Window::default_attributes()
            .with_title(&options.title)
            // Shown once a screen reader can see it.
            .with_visible(false)
            .with_inner_size(LogicalSize::new(options.width, options.height));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| e.to_string())?,
        );
        let access = accesskit_winit::Adapter::with_direct_handlers(
            event_loop, &window, Access, Access, Access,
        );
        window.set_visible(true);
        let size = window.inner_size();
        let mode = if options.uncapped {
            PresentMode::AutoNoVsync
        } else {
            PresentMode::AutoVsync
        };
        let mut context = RenderContext::new();
        let mut surface = pollster::block_on(context.create_surface(
            window.clone(),
            size.width.max(1),
            size.height.max(1),
            mode,
        ))
        .map_err(|e| e.to_string())?;
        // One frame in flight: a wheel notch shows a frame sooner.
        surface.config.desired_maximum_frame_latency = 1;
        context.configure_surface(&surface);
        let device = &context.devices[surface.dev_id];
        let info = device.adapter().get_info();
        let limits = device.device.limits();
        let room = Room::new(limits.max_storage_buffer_binding_size);
        let renderer = Renderer::new(
            &device.device,
            RendererOptions {
                antialiasing_support: AaSupport::area_only(),
                ..RendererOptions::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let gpu = Gpu {
            window,
            context,
            surface,
            renderer,
            room,
            access,
            blank: true,
        };
        Ok((gpu, format!("{} ({:?})", info.name, info.backend)))
    }

    /// Draw `canvas` and show it. Returns the ms spent waiting for the
    /// screen, or None when there was no surface to draw on this time.
    fn present(&mut self, canvas: &vello::Scene) -> Result<Option<f64>, String> {
        let config = &self.surface.config;
        let (width, height) = (config.width, config.height);
        let asked = Instant::now();
        let frame = match self.surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.context.configure_surface(&self.surface);
                self.window.request_redraw();
                return Ok(None);
            }
            _ => return Ok(None),
        };
        let waited = ms_since(asked);
        let device = &self.context.devices[self.surface.dev_id];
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
                    &self.surface.target_view,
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
            if !self.blank {
                break;
            }
            device
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| e.to_string())?;
            if self.room.collect() != Some(Outcome::Again) {
                self.blank = false;
                break;
            }
        }
        let target = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.device.create_command_encoder(&Default::default());
        self.surface.blitter.copy(
            &device.device,
            &mut encoder,
            &self.surface.target_view,
            &target,
        );
        device.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        device.queue.present(frame);
        Ok(Some(waited))
    }

    /// After the last frame for a while: true if it has to be drawn again,
    /// with the room it lacked.
    fn settle(&mut self) -> Result<bool, String> {
        self.context.devices[self.surface.dev_id]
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
        self.gpu.as_ref().map_or(1.0, |g| g.window.scale_factor())
    }

    fn redraw(&self) {
        if let Some(gpu) = &self.gpu {
            gpu.window.request_redraw();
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
        let Some(gpu) = &mut self.gpu else { return };
        gpu.context
            .resize_surface(&mut gpu.surface, size.width, size.height);
        gpu.blank = true;
        self.menu = None;
        let size = size.to_logical::<f32>(gpu.window.scale_factor());
        viewport_changed(size.width, size.height);
        self.redraw();
    }

    fn touch(&mut self, action: u8) {
        let (x, y) = self.cursor;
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
                    if let Some(old) = self.pressed.take() {
                        self.set_pressed(old, false);
                    }
                    self.set_pressed(tag, on);
                    self.pressed = on.then_some(tag);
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
        self.menu = None;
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
        self.untold = true;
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
        let (x, y) = self.cursor;
        let on = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        Self::tell(on, "topDown", String::new());
    }

    /// Tell JS where the mouse and the keyboard are, when that changed.
    /// `moved`: the mouse did, rather than what is under it.
    fn tell_states(&mut self, moved: bool) {
        let (x, y) = self.cursor;
        let over = match self.menu {
            Some(_) => 0,
            None => self.scene.path_at(x, y).last().copied().unwrap_or(0),
        };
        if self.over != over {
            self.over = over;
            let how = if moved { "moved" } else { "" };
            Self::tell(over, "topHover", how.to_owned());
        }
        let down = self.held.or(self.down).unwrap_or(0);
        if self.told_down != down {
            self.told_down = down;
            Self::tell(down, "topActive", String::new());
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

    /// The mouse's shape for what is under it.
    fn shape_cursor(&mut self) {
        let icon = if self.menu.is_some() {
            CursorIcon::Default
        } else if let Some(shape) = self.shape {
            shape
        } else if self.field_under().is_some() || self.text_under() {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        };
        if let Some(gpu) = self.gpu.as_ref().filter(|_| icon != self.icon) {
            gpu.window.set_cursor(icon);
            self.icon = icon;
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
        let (x, y) = self.cursor;
        let on = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        let data = serde_json::json!({
            "pageX": x, "pageY": y, "ctrlKey": keys.control_key(),
            "shiftKey": keys.shift_key(), "metaKey": keys.super_key(),
        });
        Self::tell_at(on, "topWheel", by, data.to_string());
    }

    /// Tell JS what files are dragged over, and of those dropped.
    fn attend_drag(&mut self, event_loop: &ActiveEventLoop) {
        if self.dragging.is_none() && self.dropped.is_empty() {
            return;
        }
        let at = self.gpu.as_ref().and_then(|gpu| pointer::over(&gpu.window));
        let (x, y) = at.map_or(self.cursor, |(x, y)| {
            let at = PhysicalPosition::new(x, y).to_logical::<f32>(self.scale());
            (at.x, at.y)
        });
        let over = self.scene.path_at(x, y).last().copied().unwrap_or(0);
        if !self.dropped.is_empty() {
            self.dragging = None;
            let files = picker::dropped(std::mem::take(&mut self.dropped));
            Self::tell_at(over, "topDrop", (x, y), files.to_string());
            // Back to waiting as it did.
            return self.redraw();
        }
        if self.dragging != Some(over) {
            self.dragging = Some(over);
            Self::tell_at(over, "topDrag", (x, y), String::new());
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + DRAG_LOOK));
    }

    /// The right button went down: the menu of the field under the mouse, or
    /// the app's.
    fn right_click(&mut self) {
        self.keyed = false;
        self.menu = None;
        self.untold = true;
        self.redraw();
        let (x, y) = self.cursor;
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
        if let Some(menu) = &mut self.menu {
            menu.end(false);
        }
    }

    /// The menu of the page's texts, when there is something to copy or a text
    /// to select there. False when there is not.
    fn open_page_menu(&mut self, at: (f32, f32)) -> bool {
        let copies = self.scene.has_picked();
        let on = self.text_under();
        let Some(gpu) = self.gpu.as_ref().filter(|_| copies || on) else {
            return false;
        };
        let size = gpu.window.inner_size();
        let size = size.to_logical::<f32>(gpu.window.scale_factor());
        let window = (size.width, size.height);
        let locale = sys_locale::get_locale().unwrap_or_default();
        let ink = self.scene.ink_near(at.0, at.1).unwrap_or(0xff00_0000);
        self.menu = Some(Menu::read(copies, ink, at, window, &locale));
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
        let (x, y) = self.cursor;
        self.scene.on_text(x, y)
            && self.asked_under() & gesture::PRESS == 0
            && self.sweeps_from(x, y)
    }

    /// The gestures the app listens to under the mouse.
    fn asked_under(&self) -> u8 {
        let (x, y) = self.cursor;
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
        let (x, y) = self.cursor;
        let pressed = self.asked_under() & (gesture::PRESS | gesture::LONG_PRESS) != 0;
        self.sweep = None;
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
        self.sweep = Some(sweep);
    }

    /// The mouse moved while it may select. True when it does.
    fn move_sweep(&mut self) -> bool {
        let (x, y) = self.cursor;
        let Some(sweep) = &mut self.sweep else {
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
            self.mouse_down = false;
            self.down = None;
            self.clicked = None;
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
        let Some(sweep) = self.sweep.as_ref().filter(|sweep| sweep.begun) else {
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
        let Some(gpu) = &self.gpu else { return };
        let size = gpu.window.inner_size();
        let size = size.to_logical::<f32>(gpu.window.scale_factor());
        let Some(tag) = self.scene.focus else { return };
        if let Some(field) = self.scene.field(tag) {
            let locale = sys_locale::get_locale().unwrap_or_default();
            let window = (size.width, size.height);
            self.menu = Some(Menu::open(tag, field, at, below, window, &locale));
        }
        self.shape_cursor();
    }

    /// Close the menu, and do what it is on if `choose`.
    fn close_menu(&mut self, choose: bool) {
        let Some(menu) = self.menu.take() else { return };
        let command = menu.command().filter(|_| choose);
        match (command, menu.tag) {
            (Some(command), Some(tag)) => {
                if let Some(field) = self.scene.field(tag) {
                    field.run(command, &mut self.clipboard);
                    self.hand_pasted(tag);
                }
            }
            (Some(Command::Copy), None) => self.copy_picked(),
            (Some(Command::SelectAll), None) => self.scene.pick_all(),
            _ => {}
        }
        self.shape_cursor();
        self.changed();
    }

    /// A key while the menu is open: it has the keyboard.
    fn menu_takes(&mut self, key: &Key) {
        let Some(menu) = &mut self.menu else { return };
        let Key::Named(key) = key else { return };
        match key {
            NamedKey::ArrowDown => menu.step(false),
            NamedKey::ArrowUp => menu.step(true),
            NamedKey::Home => menu.end(false),
            NamedKey::End => menu.end(true),
            NamedKey::Enter | NamedKey::Space if menu.chosen.is_some() => self.close_menu(true),
            NamedKey::Escape | NamedKey::Tab | NamedKey::ContextMenu | NamedKey::F10 => {
                self.close_menu(false);
            }
            _ => return,
        }
        self.untold = true;
        self.redraw();
    }

    /// Space no longer holds anything down. Returns what it did.
    fn let_go(&mut self) -> Option<i32> {
        let held = self.held.take()?;
        self.set_pressed(held, false);
        self.redraw();
        Some(held)
    }

    /// Something was typed.
    fn typed(&mut self, input: Input) {
        self.keyed = true;
        self.queue.push_back(Typed {
            input,
            modifiers: self.modifiers,
        });
        self.take_typed();
    }

    /// What was typed, up to a key the app has to answer for.
    fn take_typed(&mut self) {
        while self.heard.is_none() {
            let Some(Typed { input, modifiers }) = self.queue.pop_front() else {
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
        let pressed = event.state == ElementState::Pressed;
        let focus = self.scene.focus;
        let field = focus.and_then(|tag| self.scene.field(tag));
        let (in_field, multiline) = field
            .as_ref()
            .map_or((false, false), |f| (true, f.multiline));
        let value = field.map(|field| field.value());
        if self.menu.is_none() {
            if pressed && keyboard::take(&event, modifiers, in_field) {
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
                    self.heard = Some(Heard {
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
        let Some(heard) = self.heard.take_if(|heard| heard.id == id) else {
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
        } else if let Some(tag) = self.scene.focusable_named(id, *inside) {
            self.wanted = None;
            self.focus(Some(tag), self.keyed);
            self.scene.reveal(tag);
            self.untold = true;
            self.redraw();
        }
    }

    /// Give the app the files pasted in a field.
    fn hand_pasted(&mut self, tag: i32) {
        let tell = move |paths| {
            let files = picker::dropped(paths);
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
            if let Some(held) = self.held.filter(|_| space) {
                self.let_go();
                self.press(held);
            }
            return;
        }
        if self.menu.is_some() {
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
                    self.held = Some(tag);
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
        self.untold = true;
        self.redraw();
    }

    /// What a screen reader's user asks for.
    fn asked(&mut self, request: ActionRequest) {
        if let Some(menu) = &mut self.menu {
            if let Some(index) = access::menu_item_of(request.target_node, menu) {
                if menu.items[index].enabled {
                    menu.chosen = Some(index);
                    if request.action == Action::Click {
                        self.close_menu(true);
                    }
                }
                self.untold = true;
                return self.redraw();
            }
        }
        let Some((tag, line)) = access::view_of(request.target_node) else {
            return;
        };
        self.untold = true;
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
        if self.menu.is_some() {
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
        let (x, y) = self.cursor;
        let tag = *self.scene.path_at(x, y).last()?;
        self.scene.field(tag)?.editable.then_some(tag)
    }

    /// The mouse went down. True when a field took it.
    fn click(&mut self) -> bool {
        self.keyed = false;
        self.wanted = None;
        let field = self.field_under();
        let (x, y) = self.cursor;
        self.focus(field.or_else(|| self.scene.focusable_at(x, y)), false);
        self.selecting = field;
        let (within, apart) = DOUBLE_CLICK;
        let clicks = match self.clicked {
            Some((when, at, clicks))
                if when.elapsed() < within && (at.0 - x).hypot(at.1 - y) < apart =>
            {
                clicks % 3 + 1
            }
            _ => 1,
        };
        self.clicked = Some((Instant::now(), (x, y), clicks));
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
        let (x, y) = self.cursor;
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
        let of_field = self.menu.as_ref().is_some_and(|menu| menu.tag.is_some());
        if of_field && editable != Some(true) {
            self.menu = None;
        }
        let blinks = self.blink.elapsed().as_millis() / BLINK.as_millis();
        self.scene.caret = self.active && blinks.is_multiple_of(2);
        event_loop.set_control_flow(if editable == Some(true) && self.active {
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
        let Some(gpu) = &self.gpu else { return };
        if self.ime != area.is_some() {
            self.ime = area.is_some();
            gpu.window.set_ime_allowed(self.ime);
        }
        if let Some(area) = area.filter(|area| *area != self.ime_area) {
            self.ime_area = area;
            let [x, mut y, w, h] = area;
            if below_the_point(event_loop) {
                y += h;
            }
            gpu.window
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
                    self.untold = true;
                    if self.scene.apply(&ops).is_err() {
                        self.fail(event_loop, "unreadable mount operations".to_owned());
                        return false;
                    }
                    if let Some(tag) = self.scene.back.take() {
                        self.focus(Some(tag), self.keyed);
                    }
                }
                Post::Scroll { tag, by, to_end } => self.scene.scroll_by(tag, by, to_end),
                Post::ScrollTo { tag, y, smooth } => self.scene.scroll_to(tag, y, smooth),
                Post::Image { key, image } => self.scene.images.loaded(&key, image),
                Post::Listened => self.untold = true,
                Post::Asked(request) => self.asked(request),
                Post::Cursor(shape) => {
                    self.shape = shape;
                    self.shape_cursor();
                }
                Post::KeyAnswer { id, prevented } => self.answered(id, prevented),
                Post::Focus {
                    id: Some(id),
                    inside,
                } => self.wanted = Some((id, inside, Instant::now())),
                Post::Focus { id: None, .. } => {
                    self.wanted = None;
                    self.focus(None, false);
                }
                Post::Dialog(dialog) => {
                    let window = self.gpu.as_ref().map(|gpu| &*gpu.window);
                    dialog.show(window, &self.options.title);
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
                self.untold = true;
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

        self.untold |= self.scene.play(self.started.elapsed().as_secs_f64());

        let scale = self.scale();
        let Some(gpu) = &mut self.gpu else { return };
        let config = &gpu.surface.config;
        let (width, height) = (f64::from(config.width), f64::from(config.height));
        paint::paint(&mut self.scene, &mut self.canvas, scale, width, height);
        if let Some(menu) = &self.menu {
            paint::paint_menu(menu, &mut self.canvas, scale);
        }
        let waited = match gpu.present(&self.canvas) {
            Ok(waited) => waited,
            Err(failure) => return self.fail(event_loop, failure),
        };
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
            || self.mouse_down
            || self.options.bench_frames > 0;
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
        if !self.untold || (moving && self.told.elapsed() < ACCESS_EVERY) {
            return;
        }
        self.untold = false;
        self.told = Instant::now();
        let (scale, title) = (self.scale(), &self.options.title);
        if let Some(gpu) = &mut self.gpu {
            let (scene, menu) = (&mut self.scene, self.menu.as_ref());
            gpu.access
                .update_if_active(|| access::tree(scene, menu, title, scale));
        }
    }

    /// Benchmark: scroll the first scroll view up and down, 30 dp a frame,
    /// a second after the first views showed. True on a frame to measure.
    fn bench_step(&mut self) -> bool {
        let ready = self
            .report
            .first_frame
            .is_some_and(|at| at.elapsed().as_secs() >= 1);
        if self.options.bench_frames == 0 || !ready {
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
        if self.gpu.is_some() {
            return;
        }
        match Gpu::open(event_loop, &self.options) {
            Ok((gpu, adapter)) => {
                let size = gpu.window.inner_size();
                self.gpu = Some(gpu);
                self.report.adapter = adapter;
                // The window manager had the last word on the size.
                self.resized(size);
            }
            Err(failure) => self.fail(event_loop, failure),
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        // The caret blinks.
        if let StartCause::ResumeTimeReached { .. } = cause {
            self.redraw();
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        self.redraw();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.attend_drag(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(gpu) = &mut self.gpu {
            gpu.access.process_event(&gpu.window, &event);
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.frame(event_loop),
            WindowEvent::Resized(size) => self.resized(size),
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(size) = self.gpu.as_ref().map(|g| g.window.inner_size()) {
                    self.resized(size);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.to_logical::<f32>(self.scale());
                self.cursor = (at.x, at.y);
                if let Some(tag) = self.selecting {
                    return self.drag(tag);
                }
                if let Some(menu) = &mut self.menu {
                    let before = menu.chosen;
                    menu.point(at.x, at.y);
                    if menu.chosen != before {
                        self.untold = true;
                        self.redraw();
                    }
                    return;
                }
                if self.move_sweep() {
                    return;
                }
                self.shape_cursor();
                self.tell_states(true);
                if self.mouse_down {
                    self.touch(gesture::MOVE);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = (-1.0, -1.0);
                self.tell_states(true);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                // Not in the middle of what the left one does.
                if self.selecting.is_none() && self.sweep.is_none() && !self.mouse_down {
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
                if let Some(menu) = &self.menu {
                    let on_menu = menu.holds(self.cursor.0, self.cursor.1);
                    if !on_menu || (!down && menu.chosen.is_some()) {
                        self.close_menu(on_menu);
                    }
                    return;
                }
                let (x, y) = self.cursor;
                self.down = (down && !self.scene.disabled_at(x, y))
                    .then(|| self.scene.path_at(x, y).last().copied())
                    .flatten();
                self.redraw();
                if down {
                    self.tell_down();
                }
                let on_field = if down {
                    self.click()
                } else {
                    let field = self.selecting.take();
                    // As a browser: only a press that ends where it began.
                    if let Some(tag) = field.filter(|tag| self.field_under() == Some(*tag)) {
                        self.press(tag);
                    }
                    field.is_some()
                };
                if on_field {
                    return;
                }
                if !down && self.sweep.take().is_some_and(|sweep| sweep.begun) {
                    self.shape_cursor();
                    self.tell_states(true);
                }
                self.mouse_down = down;
                self.touch(if self.mouse_down {
                    gesture::DOWN
                } else {
                    gesture::UP
                });
            }
            WindowEvent::Focused(active) => {
                self.active = active;
                self.blink = Instant::now();
                self.redraw();
                if !active {
                    self.menu = None;
                    self.down = None;
                    self.untold = true;
                    self.let_go();
                    self.selecting = None;
                    self.sweep = None;
                    if std::mem::take(&mut self.mouse_down) {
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
                self.dragging.get_or_insert(0);
            }
            WindowEvent::HoveredFileCancelled => {
                if self.dragging.take().is_some() {
                    Self::tell(0, "topDrag", String::new());
                    self.redraw();
                }
            }
            // One event a file: told together, before the loop waits.
            WindowEvent::DroppedFile(path) => self.dropped.push(path),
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
                let (x, y) = self.cursor;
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
