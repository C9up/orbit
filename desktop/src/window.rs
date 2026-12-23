//! The window: winit's loop on the process's main thread, the GPU surface,
//! the mouse. JS runs on another thread and only ever posts here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use orbit_host::{gesture, motion};
use vello::peniko::color::palette::css::WHITE;
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture, PresentMode};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::js;
use crate::paint;
use crate::scene::{Kind, Reader, Scene};

/// How far one wheel notch scrolls, in dp (what Chromium does on Linux).
const NOTCH: f32 = 53.0;

/// What JS posts, applied in the order it came.
pub enum Post {
    Ops(Vec<u8>),
    Scroll { tag: i32, by: f32, to_end: bool },
    Quit(i32),
}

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
    offsets: Vec<(i32, f32)>,
    bench_left: Option<usize>,
    bench_down: bool,
    report: Report,
    failure: Option<String>,
}

/// Run the window until it closes. Blocks: call it on the main thread.
pub fn run(options: Options) -> Result<Report, String> {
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
            .with_inner_size(LogicalSize::new(options.width, options.height));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| e.to_string())?,
        );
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
        self.renderer
            .render_to_texture(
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
            )
            .map_err(|e| e.to_string())?;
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
        let size = size.to_logical::<f32>(gpu.window.scale_factor());
        viewport_changed(size.width, size.height);
        self.redraw();
    }

    fn touch(&mut self, action: u8) {
        let (x, y) = self.cursor;
        let hit = if action == gesture::DOWN {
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

    /// What JS posted. False when the app is closing.
    fn take_posts(&mut self, event_loop: &ActiveEventLoop) -> bool {
        // Before the queue is read: what comes later wakes the loop again.
        AWAKE.store(false, Ordering::Release);
        let posts = std::mem::take(&mut *lock(&POSTS));
        for post in posts {
            match post {
                Post::Ops(ops) => {
                    if self.scene.apply(&ops).is_err() {
                        self.fail(event_loop, "unreadable mount operations".to_owned());
                        return false;
                    }
                }
                Post::Scroll { tag, by, to_end } => self.scene.scroll_by(tag, by, to_end),
                Post::Quit(code) => {
                    self.report.code = code;
                    event_loop.exit();
                    return false;
                }
            }
        }
        true
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let began = Instant::now();
        if !self.take_posts(event_loop) {
            return;
        }
        if JS_FRAME.swap(false, Ordering::AcqRel) {
            js::frame();
        }
        let interval = self.last_frame.map(ms_since);
        let benching = self.bench_step();
        let now = self.now_ns();
        let dt = interval.map_or(1.0 / 60.0, |ms| (ms / 1e3).min(0.05)) as f32;
        let gliding = self.scene.glide(dt);
        let offsets = self.scene.offsets();
        for (tag, y) in &offsets {
            if !self.offsets.contains(&(*tag, *y)) {
                dispatch(Event {
                    tag: *tag,
                    kind: "topScroll".to_owned(),
                    x: 0.0,
                    y: f64::from(*y),
                    data: String::new(),
                });
            }
        }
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

        let scale = self.scale();
        let Some(gpu) = &mut self.gpu else { return };
        let config = &gpu.surface.config;
        let (width, height) = (f64::from(config.width), f64::from(config.height));
        paint::paint(&mut self.scene, &mut self.canvas, scale, width, height);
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
        let moving = gliding || animating || self.mouse_down || self.options.bench_frames > 0;
        self.last_frame = moving.then_some(began);
        if moving {
            self.redraw();
        }
        if self.bench_left == Some(0) {
            event_loop.exit();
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

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        self.redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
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
                if self.mouse_down {
                    self.touch(gesture::MOVE);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.mouse_down = state == ElementState::Pressed;
                self.touch(if self.mouse_down {
                    gesture::DOWN
                } else {
                    gesture::UP
                });
            }
            WindowEvent::Focused(false) if self.mouse_down => {
                self.mouse_down = false;
                self.touch(gesture::CANCEL);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dy, smooth) = match delta {
                    MouseScrollDelta::LineDelta(_, lines) => (-lines * NOTCH, true),
                    MouseScrollDelta::PixelDelta(PhysicalPosition { y, .. }) => {
                        (-(y / self.scale()) as f32, false)
                    }
                };
                let (x, y) = self.cursor;
                self.scene.wheel(x, y, dy, smooth);
                self.redraw();
            }
            _ => {}
        }
    }
}
