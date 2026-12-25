//! An animated image as it plays: GIF, WebP and PNG.
//!
//! One frame at a time, decoded while the one before shows. A loop of a few
//! seconds holds hundreds of them, which would take more memory than the rest
//! of the app. A frame that is not taken stops it: nothing is decoded for a view
//! off screen, nor for a window that does not draw.

use std::io::Cursor;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::LoopCount;
use image::{AnimationDecoder, Frames, ImageFormat as Format, ImageResult};

use super::{lock, premultiply, shrink, to_data, Decoded};
use crate::window;

/// How many play at once. Each has a thread: past that, the first frame shows.
const MOST: usize = 16;
/// A frame said to last less shows for `USUAL`, as in browsers: old GIFs say 0.
const SHORTEST: Duration = Duration::from_millis(11);
const USUAL: Duration = Duration::from_millis(100);
/// How often a reel nobody takes from looks whether its view is gone.
const LOOK: Duration = Duration::from_millis(250);

static PLAYING: AtomicUsize = AtomicUsize::new(0);

/// What an animated image is read from again, each time it loops. Zeroed when
/// the last view that plays it goes: it may be an app's own bytes.
pub struct Source {
    bytes: Vec<u8>,
    format: Format,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.bytes.fill(0);
    }
}

impl Source {
    /// None when it has one frame only, as far as its header says.
    pub fn of(bytes: &[u8], format: Format) -> Option<Source> {
        let from = Cursor::new(bytes);
        let moves = match format {
            // Only its second frame would say.
            Format::Gif => true,
            Format::WebP => WebPDecoder::new(from).is_ok_and(|webp| webp.has_animation()),
            Format::Png => PngDecoder::new(from).is_ok_and(|png| png.is_apng().unwrap_or(false)),
            _ => false,
        };
        moves.then(|| Source {
            bytes: bytes.to_vec(),
            format,
        })
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    fn frames(&self) -> ImageResult<(Frames<'_>, LoopCount)> {
        fn read<'a>(decoder: impl AnimationDecoder<'a>) -> (Frames<'a>, LoopCount) {
            let count = decoder.loop_count();
            (decoder.into_frames(), count)
        }
        let from = Cursor::new(&self.bytes[..]);
        Ok(match self.format {
            Format::WebP => read(WebPDecoder::new(from)?),
            Format::Png => read(PngDecoder::new(from)?.apng()?),
            _ => {
                let (frames, count) = read(GifDecoder::new(from)?);
                let count = match count {
                    // Its number is of the times after the first.
                    LoopCount::Finite(again) => LoopCount::Finite(again.saturating_add(1)),
                    // `image` says so too of one that says nothing: it plays once.
                    LoopCount::Infinite if !self.loops() => LoopCount::Finite(NonZeroU32::MIN),
                    LoopCount::Infinite => LoopCount::Infinite,
                };
                (frames, count)
            }
        })
    }

    /// Whether a GIF has the extension that makes it loop.
    fn loops(&self) -> bool {
        let named = |name: &[u8]| name == b"NETSCAPE2.0" || name == b"ANIMEXTS1.0";
        self.bytes.windows(11).any(named)
    }
}

/// The next frame, from the thread that decodes to the window's.
#[derive(Default)]
struct Slot {
    next: Mutex<Option<Arc<Decoded>>>,
    taken: Condvar,
}

pub struct Reel {
    /// The first frame, as it was decoded for the view: what it is a reel of.
    still: Arc<Decoded>,
    now: Arc<Decoded>,
    slot: Arc<Slot>,
}

impl Reel {
    /// Play `still`, when it is animated.
    pub fn start(still: &Arc<Decoded>) -> Option<Reel> {
        let source = Arc::clone(still.source.as_ref()?);
        if PLAYING.fetch_add(1, Ordering::AcqRel) >= MOST {
            PLAYING.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        struct Playing;
        impl Drop for Playing {
            fn drop(&mut self) {
                PLAYING.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let playing = Playing;
        let slot = Arc::new(Slot::default());
        let to = Arc::clone(&slot);
        let (natural, size) = (still.natural, (still.data.width, still.data.height));
        let work = move || {
            let _playing = playing;
            // The last frame stays if one of them is damaged.
            let _ = play(&source, natural, size, &to);
        };
        let name = "orbit-reel".to_owned();
        std::thread::Builder::new().name(name).spawn(work).ok()?;
        Some(Reel {
            still: Arc::clone(still),
            now: Arc::clone(still),
            slot,
        })
    }

    pub fn is_of(&self, still: &Arc<Decoded>) -> bool {
        Arc::ptr_eq(&self.still, still)
    }

    /// The frame to draw now.
    pub fn frame(&mut self) -> Arc<Decoded> {
        if let Some(next) = lock(&self.slot.next).take() {
            self.now = next;
            self.slot.taken.notify_one();
        }
        Arc::clone(&self.now)
    }
}

/// Only the thread holds the slot: the view is gone.
fn alone(slot: &Arc<Slot>) -> bool {
    Arc::strong_count(slot) == 1
}

fn play(source: &Source, natural: [u32; 2], size: (u32, u32), slot: &Arc<Slot>) -> ImageResult<()> {
    let mut left = match source.frames()?.1 {
        LoopCount::Infinite => None,
        LoopCount::Finite(times) => Some(times.get()),
    };
    // When the frame that shows has shown enough.
    let mut due = Instant::now();
    let mut first = true;
    loop {
        let mut frames = 0_usize;
        for frame in source.frames()?.0 {
            let frame = frame?;
            frames += 1;
            let (ms, per) = frame.delay().numer_denom_ms();
            let lasts = Duration::from_secs_f64(f64::from(ms) / f64::from(per.max(1)) / 1e3);
            let lasts = if lasts < SHORTEST { USUAL } else { lasts };
            // The view has the first frame already.
            if !std::mem::take(&mut first) {
                let mut pixels = frame.into_buffer();
                premultiply(&mut pixels);
                let next = Decoded {
                    data: to_data(shrink(pixels, size)),
                    natural,
                    source: None,
                };
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                if !hand(slot, next) {
                    return Ok(());
                }
                // Late, or not taken for a while: it goes on from here.
                due = due.max(Instant::now());
            }
            due += lasts;
        }
        if let Some(left) = &mut left {
            *left -= 1;
        }
        if frames < 2 || left == Some(0) {
            return Ok(());
        }
    }
}

/// Give the window its next frame, once it took the one before. False when
/// the view is gone.
fn hand(slot: &Arc<Slot>, next: Decoded) -> bool {
    let mut held = lock(&slot.next);
    while held.is_some() {
        if alone(slot) {
            return false;
        }
        let waited = slot.taken.wait_timeout(held, LOOK);
        held = waited.unwrap_or_else(|e| e.into_inner()).0;
    }
    if alone(slot) {
        return false;
    }
    *held = Some(Arc::new(next));
    drop(held);
    window::wake();
    true
}
