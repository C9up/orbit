//! `<img>`: where images come from, decoded off the window's thread at the
//! size they are shown, as OrbitImage.kt does on Android.
//!
//! Sources, as src/template.ts writes them: `https://…`, `file:<path>`,
//! `asset:<name>` (built in, see assets.rs) and `bytes:<n>`, which JS handed
//! over for that view: kept in memory only, and zeroed when the view goes.
//!
//! Only the images on screen are held for sure. The others stay in a cache of
//! bounded size, and are decoded again if they left it.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use image::imageops::{self, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageBuffer, ImageDecoder, ImageReader, Pixel, RgbaImage};
use serde_json::Value;
use vello::kurbo::{Affine, Rect};
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

use self::reel::{Reel, Source};
use crate::assets;
use crate::window::{self, Post};

/// A source larger than this is refused, not read.
const MAX_SOURCE: u64 = 64 << 20;
/// An image that decodes to more than this is refused, whatever its view.
const MAX_DECODED: u64 = 512 << 20;
/// No decoded side exceeds this.
const MAX_SIDE: f32 = 4096.0;
/// What the cache keeps, in bytes of decoded pixels.
const CACHE: usize = 32 << 20;
/// One that decodes to more than this is decoded alone: a phone's photo takes
/// 36 MB before it is scaled down.
const LARGE: u64 = 8 << 20;
const WORKERS: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Fit {
    Fill,
    Cover,
    Contain,
    None,
    ScaleDown,
    /// Decoded at its natural size: what a view box is cut from.
    Whole,
}

/// `object-view-box`, in the image's own px.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ViewBox {
    Xywh([f64; 4]),
    /// Top, right, bottom, left.
    Inset([f64; 4]),
}

/// orbit-host's IMAGE payload.
#[derive(Clone, PartialEq, Debug)]
pub struct Props {
    src: String,
    fit: Fit,
    pub smooth: bool,
    view_box: Option<ViewBox>,
    /// What a screen reader says.
    pub alt: String,
}

impl Props {
    pub fn read(props: &Value) -> Props {
        let text = |key: &str| props[key].as_str().unwrap_or("");
        let (kind, numbers) = text("viewBox").split_once(' ').unwrap_or(("", ""));
        let numbers: Vec<f64> = numbers
            .split(' ')
            .filter_map(|number| number.parse().ok())
            .collect();
        let view_box = <[f64; 4]>::try_from(numbers).ok().map(|numbers| {
            if kind == "xywh" {
                ViewBox::Xywh(numbers)
            } else {
                ViewBox::Inset(numbers)
            }
        });
        Props {
            src: text("src").to_owned(),
            fit: match text("fit") {
                "cover" => Fit::Cover,
                "contain" => Fit::Contain,
                "none" => Fit::None,
                "scale-down" => Fit::ScaleDown,
                _ => Fit::Fill,
            },
            smooth: text("rendering") != "pixelated",
            view_box,
            alt: text("alt").to_owned(),
        }
    }

    /// How the source is decoded, which another view box does not change.
    fn decoding(&self) -> Fit {
        self.view_box.map_or(self.fit, |_| Fit::Whole)
    }

    /// How `image` is drawn in a view `w` × `h` dp: which of its pixels, and
    /// their transform to the view.
    pub fn place(&self, image: &Decoded, w: f64, h: f64) -> Option<(Rect, Affine)> {
        let (pixels_w, pixels_h) = (f64::from(image.data.width), f64::from(image.data.height));
        let natural = image.natural.map(f64::from);
        let whole = Rect::new(0.0, 0.0, natural[0], natural[1]);
        let shown = match self.view_box {
            None => whole,
            Some(ViewBox::Xywh([x, y, w, h])) => Rect::new(x, y, x + w, y + h),
            Some(ViewBox::Inset([top, right, bottom, left])) => {
                Rect::new(left, top, natural[0] - right, natural[1] - bottom)
            }
        };
        let (shown_w, shown_h) = (shown.x1 - shown.x0, shown.y1 - shown.y0);
        if shown_w <= 0.0 || shown_h <= 0.0 || w <= 0.0 || h <= 0.0 {
            return None;
        }
        let (x, y) = (w / shown_w, h / shown_h);
        // In dp per px of the source: 1 shows its natural size.
        let (x, y) = match self.fit {
            Fit::Fill | Fit::Whole => (x, y),
            Fit::Cover => (x.max(y), x.max(y)),
            Fit::Contain => (x.min(y), x.min(y)),
            Fit::None => (1.0, 1.0),
            Fit::ScaleDown => (x.min(y).min(1.0), x.min(y).min(1.0)),
        };
        let to_view = Affine::translate(((w - shown_w * x) / 2.0, (h - shown_h * y) / 2.0))
            * Affine::scale_non_uniform(x, y)
            * Affine::translate((-shown.x0, -shown.y0));
        // From the source's px to those that were decoded.
        let (decoded_x, decoded_y) = (pixels_w / natural[0], pixels_h / natural[1]);
        let part = shown.intersect(whole);
        let part = Rect::new(
            part.x0 * decoded_x,
            part.y0 * decoded_y,
            part.x1 * decoded_x,
            part.y1 * decoded_y,
        );
        let to_view = to_view * Affine::scale_non_uniform(1.0 / decoded_x, 1.0 / decoded_y);
        (part.area() > 0.0).then_some((part, to_view))
    }
}

pub struct Decoded {
    pub data: ImageData,
    /// The source's own size, in px.
    natural: [u32; 2],
    /// What an animated one goes on from.
    source: Option<Arc<Source>>,
}

impl Decoded {
    fn bytes(&self) -> usize {
        let source = self.source.as_ref().map_or(0, |source| source.len());
        self.data.width as usize * self.data.height as usize * 4 + source
    }
}

/// A source decoded for a size in device px.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    src: String,
    fit: Fit,
    size: (u32, u32),
    /// The view whose bytes it is; 0 for any other source.
    tag: i32,
}

/// What a view on screen shows.
struct Shown {
    /// The window it shows in.
    window: i32,
    props: Props,
    image: Option<Arc<Decoded>>,
    /// The size `image` was asked for, or the one that failed.
    asked: (u32, u32),
    loading: Option<Key>,
    /// `image` as it plays, when it is animated.
    reel: Option<Reel>,
    frame: u64,
}

#[derive(Default)]
pub struct Images {
    shown: HashMap<i32, Shown>,
    /// The decoded images, each with the frame it was last shown in.
    cache: HashMap<Key, (Arc<Decoded>, u64)>,
    /// The views that wait for each load under way.
    loading: HashMap<Key, Vec<i32>>,
    /// The window being painted.
    pub window: i32,
    frame: u64,
    jobs: Option<Sender<Key>>,
}

impl Images {
    /// The image of a view that draws now, `size` device px. Loads it, or
    /// loads it larger, when it has to: `loaded` comes later.
    pub fn show(&mut self, tag: i32, props: &Props, size: (u32, u32)) -> Option<Arc<Decoded>> {
        let image = self.find(tag, props, size)?;
        let shown = self.shown.get_mut(&tag)?;
        if image.source.is_none() {
            shown.reel = None;
            return Some(image);
        }
        if !shown.reel.as_ref().is_some_and(|reel| reel.is_of(&image)) {
            shown.reel = Reel::start(&image);
        }
        Some(shown.reel.as_mut().map_or(image, Reel::frame))
    }

    fn find(&mut self, tag: i32, props: &Props, size: (u32, u32)) -> Option<Arc<Decoded>> {
        let (frame, window) = (self.frame, self.window);
        let shown = self.shown.entry(tag).or_insert_with(|| Shown {
            window,
            props: props.clone(),
            image: None,
            asked: (0, 0),
            loading: None,
            reel: None,
            frame,
        });
        shown.frame = frame;
        if shown.props != *props {
            let same = shown.props.src == props.src && shown.props.decoding() == props.decoding();
            shown.props = props.clone();
            if !same {
                shown.image = None;
                shown.asked = (0, 0);
                shown.loading = None;
            }
        }
        let fit = props.decoding();
        // Shrunk, it keeps what it has; one decoded whole has it all.
        let enough = if fit == Fit::Whole {
            shown.asked.0 > 0
        } else {
            size.0 <= shown.asked.0 && size.1 <= shown.asked.1
        };
        let empty = props.src.is_empty() || size.0 == 0 || size.1 == 0;
        // One load at a time: a window being resized asks for many sizes.
        if enough || empty || shown.loading.is_some() {
            return shown.image.clone();
        }
        shown.asked = size;
        let key = Key {
            src: props.src.clone(),
            fit,
            size: if fit == Fit::Whole { (0, 0) } else { size },
            tag: if props.src.starts_with("bytes:") {
                tag
            } else {
                0
            },
        };
        if let Some((image, used)) = self.cache.get_mut(&key) {
            *used = frame;
            shown.image = Some(Arc::clone(image));
            return shown.image.clone();
        }
        shown.loading = Some(key.clone());
        let image = shown.image.clone();
        let waiting = self.loading.entry(key.clone()).or_default();
        waiting.push(tag);
        if waiting.len() == 1 {
            let jobs = self.jobs.get_or_insert_with(start_workers);
            let _ = jobs.send(key);
        }
        image
    }

    /// After every view was drawn: let go of what is off screen.
    pub fn frame_done(&mut self) {
        let frame = self.frame;
        // A load under way goes on, for the cache.
        let window = self.window;
        self.shown
            .retain(|_, shown| shown.window != window || shown.frame == frame);
        self.frame += 1;
    }

    /// A worker's answer: `Post::Image`.
    pub fn loaded(&mut self, key: &Key, image: Result<Decoded, String>) {
        let waiting = self.loading.remove(key).unwrap_or_default();
        let image = image
            .map(Arc::new)
            .map_err(|error| eprintln!("image {}: {error}", brief(&key.src)))
            .ok();
        for tag in waiting {
            let Some(shown) = self.shown.get_mut(&tag) else {
                continue;
            };
            if shown.loading.as_ref() == Some(key) {
                shown.loading = None;
                // One that grew keeps what it shows if the larger one fails.
                shown.image = image.clone().or(shown.image.take());
            }
        }
        // A view's own bytes go with it: `release` may have come before.
        let gone = key.tag != 0 && !lock(bytes()).contains_key(&key.tag);
        if let Some(image) = image.filter(|_| !gone) {
            self.cache.insert(key.clone(), (image, self.frame));
            self.trim(CACHE);
        }
    }

    fn trim(&mut self, limit: usize) {
        let mut total: usize = self.cache.values().map(|(image, _)| image.bytes()).sum();
        while total > limit {
            let oldest = self.cache.iter().min_by_key(|(_, (_, used))| *used);
            let Some(key) = oldest.map(|(key, _)| key.clone()) else {
                return;
            };
            if let Some((image, _)) = self.cache.remove(&key) {
                total -= image.bytes();
            }
        }
    }

    /// The view is gone: so are the bytes it was given, and their pixels.
    pub fn release(&mut self, tag: i32) {
        self.shown.remove(&tag);
        if let Some(mut held) = lock(bytes()).remove(&tag) {
            held.fill(0);
            self.cache.retain(|key, _| key.tag != tag);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn bytes() -> &'static Mutex<HashMap<i32, Vec<u8>>> {
    static BYTES: OnceLock<Mutex<HashMap<i32, Vec<u8>>>> = OnceLock::new();
    BYTES.get_or_init(Mutex::default)
}

/// JS thread: what the view `tag` shows from now on.
pub fn put(tag: i32, data: Vec<u8>) {
    if let Some(mut previous) = lock(bytes()).insert(tag, data) {
        previous.fill(0);
    }
}

fn brief(src: &str) -> String {
    src.chars().take(120).collect()
}

fn start_workers() -> Sender<Key> {
    let (jobs, queue) = channel();
    let queue = Arc::new(Mutex::new(queue));
    for _ in 0..WORKERS {
        let queue: Arc<Mutex<Receiver<Key>>> = Arc::clone(&queue);
        let work = move || loop {
            let Ok(key) = lock(&queue).recv() else { return };
            // A decoder's panic on a hostile file is that image's failure.
            let image = std::panic::catch_unwind(|| load(&key))
                .unwrap_or_else(|_| Err("the decoder panicked".to_owned()));
            window::post(Post::Image { key, image });
        };
        let started = std::thread::Builder::new()
            .name("orbit-image".to_owned())
            .spawn(work);
        if let Err(error) = started {
            eprintln!("no thread to load images: {error}");
        }
    }
    jobs
}

fn load(key: &Key) -> Result<Decoded, String> {
    if let Some(name) = key.src.strip_prefix("asset:") {
        return decode(&assets::read(name)?, key);
    }
    if let Some(path) = key.src.strip_prefix("file:") {
        return decode(&read_file(path)?, key);
    }
    if key.src.starts_with("https://") {
        return decode(&download(&key.src)?, key);
    }
    if key.src.starts_with("bytes:") {
        // A copy: the view may go, and its bytes be zeroed, meanwhile.
        let held = lock(bytes()).get(&key.tag).cloned();
        let mut held = held.ok_or("the view is gone")?;
        let decoded = decode(&held, key);
        held.fill(0);
        return decoded;
    }
    Err("not a source a desktop has".to_owned())
}

pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    // file:///C:/a.png names C:/a.png.
    let path = match path.strip_prefix('/') {
        Some(rest) if cfg!(windows) && rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => path,
    };
    let known = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !known.is_file() {
        return Err("not a file".to_owned());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut read = Vec::new();
    file.take(MAX_SOURCE + 1)
        .read_to_end(&mut read)
        .map_err(|e| e.to_string())?;
    if read.len() as u64 > MAX_SOURCE {
        return Err(too_large());
    }
    Ok(read)
}

fn too_large() -> String {
    format!("larger than {} MB", MAX_SOURCE >> 20)
}

#[cfg(not(feature = "network"))]
fn download(_url: &str) -> Result<Vec<u8>, String> {
    Err(crate::modules::lacks("network"))
}

/// https all the way, no larger than `MAX_SOURCE`.
#[cfg(feature = "network")]
fn download(url: &str) -> Result<Vec<u8>, String> {
    type Tools = (tokio::runtime::Runtime, reqwest::Client);
    static TOOLS: OnceLock<Result<Tools, String>> = OnceLock::new();
    let tools = TOOLS.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("orbit-image-net")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let client = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(TIMEOUT)
            .read_timeout(TIMEOUT)
            .user_agent("orbit")
            .build()
            .map_err(|e| e.to_string())?;
        Ok((runtime, client))
    });
    let (runtime, client) = tools.as_ref().map_err(Clone::clone)?;
    let get = async {
        let mut response = client.get(url).send().await?.error_for_status()?;
        let mut read = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            read.extend_from_slice(&chunk);
            if read.len() as u64 > MAX_SOURCE {
                return Ok(None);
            }
        }
        Ok(Some(read))
    };
    runtime
        .block_on(get)
        .map_err(|error: reqwest::Error| error.without_url().to_string())?
        .ok_or_else(too_large)
}

/// The size to decode to: enough for what the fit shows, no more than the
/// source has nor than `MAX_SIDE`.
fn target(natural: [u32; 2], fit: Fit, size: (u32, u32)) -> (u32, u32) {
    let [w, h] = natural.map(|side| side.max(1) as f32);
    let (x, y) = (size.0 as f32 / w, size.1 as f32 / h);
    let scale = match fit {
        Fit::Whole | Fit::None => 1.0,
        Fit::Cover | Fit::Fill => x.max(y),
        Fit::Contain | Fit::ScaleDown => x.min(y),
    };
    let scale = scale.min(1.0).min(MAX_SIDE / w.max(h));
    let side = |natural: f32| (natural * scale).round().max(1.0) as u32;
    (side(w), side(h))
}

fn decode(source: &[u8], key: &Key) -> Result<Decoded, String> {
    let readable = |e: image::ImageError| e.to_string();
    let reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(readable)?;
    if decoder.total_bytes() > MAX_DECODED {
        let (w, h) = decoder.dimensions();
        return Err(format!("{w} × {h} is too large to decode"));
    }
    static ALONE: Mutex<()> = Mutex::new(());
    let _alone = (decoder.total_bytes() > LARGE).then(|| lock(&ALONE));
    // A photo says how the camera was held. Turned last, when it is small.
    let orientation = decoder.orientation().map_err(readable)?;
    let sideways = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let turned = |(w, h)| if sideways { (h, w) } else { (w, h) };
    let natural = turned(decoder.dimensions());
    let natural = [natural.0, natural.1];
    let size = turned(target(natural, key.fit, key.size));
    let image = DynamicImage::from_decoder(decoder).map_err(readable)?;
    let mut image = if image.color().has_alpha() {
        let mut pixels = image.into_rgba8();
        premultiply(&mut pixels);
        DynamicImage::ImageRgba8(shrink(pixels, size))
    } else {
        DynamicImage::ImageRgb8(shrink(image.into_rgb8(), size))
    };
    image.apply_orientation(orientation);
    // One that is turned too stays still: no camera makes any.
    let source = format
        .filter(|_| orientation == Orientation::NoTransforms)
        .and_then(|format| Source::of(source, format));
    Ok(Decoded {
        data: to_data(image.into_rgba8()),
        natural,
        source: source.map(Arc::new),
    })
}

/// Premultiplied pixels, as vello takes them.
fn to_data(pixels: RgbaImage) -> ImageData {
    let (width, height) = pixels.dimensions();
    ImageData {
        data: Blob::new(Arc::new(pixels.into_raw())),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width,
        height,
    }
}

type Pixels<P> = ImageBuffer<P, Vec<u8>>;

fn shrink<P: Pixel<Subpixel = u8> + 'static>(mut pixels: Pixels<P>, size: (u32, u32)) -> Pixels<P> {
    let (w, h) = size;
    // Averaged in blocks down to near its size, then smoothly: as good, and
    // much less work and memory than filtering a whole photo.
    if pixels.width() > w * 4 && pixels.height() > h * 4 {
        pixels = imageops::thumbnail(&pixels, w * 2, h * 2);
    }
    if pixels.dimensions() == size {
        return pixels;
    }
    imageops::resize(&pixels, w, h, FilterType::Triangle)
}

/// Before scaling: a transparent pixel's colour must not show at the edges.
fn premultiply(pixels: &mut RgbaImage) {
    for pixel in pixels.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        if a < 255 {
            let by = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
            pixel.0 = [by(r), by(g), by(b), a];
        }
    }
}

mod reel;
#[cfg(test)]
mod tests;
