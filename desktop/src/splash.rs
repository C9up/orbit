//! What a window shows until the GPU is ready: the app's icon and a bar that
//! moves. Drawn without the GPU, which is busy compiling its programs: a
//! moment, but seconds the first time on some computers.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::RgbaImage;
use winit::dpi::PhysicalSize;
use winit::window::Window;

/// Between two images of the bar.
pub const TICK: Duration = Duration::from_millis(33);
/// A start shorter than this shows the background only: no flash of an icon.
const PATIENCE: Duration = Duration::from_millis(300);
const ICON: f64 = 96.0;
/// The bar's, and the gap above it.
const BAR: (f64, f64, f64) = (96.0, 4.0, 28.0);
/// Seconds the bar takes to cross.
const CROSSING: f64 = 1.2;

/// `#rrggbb`, from the app's desktop.json.
const BACKGROUND: Option<&str> = option_env!("ORBIT_APP_BACKGROUND");

pub struct Splash {
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    since: Instant,
    icon: Option<RgbaImage>,
    /// The icon as large as it shows.
    fitted: Option<RgbaImage>,
}

#[cfg(orbit_icon)]
pub fn icon() -> Option<RgbaImage> {
    let png = image::load_from_memory(include_bytes!(env!("ORBIT_APP_ICON"))).ok()?;
    Some(png.into_rgba8())
}

#[cfg(not(orbit_icon))]
pub const fn icon() -> Option<RgbaImage> {
    None
}

fn background() -> u32 {
    let hex = BACKGROUND.and_then(|colour| colour.strip_prefix('#'));
    hex.and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .map_or(0xffffff, |colour| colour & 0xffffff)
}

fn mix(under: u32, over: [u8; 3], alpha: u32) -> u32 {
    let channel = |shift: u32, over: u8| {
        let under = (under >> shift) & 0xff;
        ((under * (255 - alpha) + u32::from(over) * alpha + 127) / 255) << shift
    };
    channel(16, over[0]) | channel(8, over[1]) | channel(0, over[2])
}

impl Splash {
    /// None where the system lets nothing be drawn so.
    pub fn new(window: &Arc<Window>) -> Option<Splash> {
        let context = softbuffer::Context::new(window.clone()).ok()?;
        Some(Splash {
            surface: softbuffer::Surface::new(&context, window.clone()).ok()?,
            since: Instant::now(),
            icon: icon(),
            fitted: None,
        })
    }

    pub fn draw(&mut self, size: PhysicalSize<u32>, scale: f64) {
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        let side = (ICON * scale) as u32;
        if self.fitted.as_ref().is_none_or(|icon| icon.width() != side) {
            self.fitted = self.icon.as_ref().map(|icon| {
                image::imageops::resize(icon, side, side, image::imageops::FilterType::Triangle)
            });
        }
        // What fails to draw leaves the window as it was.
        let _ = self.surface.resize(width, height).and_then(|()| {
            let mut pixels = self.surface.buffer_mut()?;
            let icon = self.fitted.as_ref();
            compose(&mut pixels, size, scale, icon, self.since.elapsed());
            pixels.present()
        });
    }
}

fn compose(
    pixels: &mut [u32],
    size: PhysicalSize<u32>,
    scale: f64,
    icon: Option<&RgbaImage>,
    waited: Duration,
) {
    let ground = background();
    pixels.fill(ground);
    if waited < PATIENCE {
        return;
    }
    let (width, height) = (size.width as usize, size.height as usize);
    let side = icon.map_or(0, |icon| icon.width() as usize);
    let [long, thick, gap] = [BAR.0, BAR.1, BAR.2].map(|dp| (dp * scale) as usize);
    let top = height.saturating_sub(side + gap + thick) / 2;
    let mut put = |x: usize, y: usize, colour: [u8; 3], alpha: u32| {
        if x < width && y < height {
            let pixel = &mut pixels[y * width + x];
            *pixel = mix(*pixel, colour, alpha);
        }
    };
    if let Some(icon) = icon {
        let left = width.saturating_sub(side) / 2;
        for (x, y, pixel) in icon.enumerate_pixels() {
            let [r, g, b, a] = pixel.0;
            put(left + x as usize, top + y as usize, [r, g, b], a.into());
        }
    }
    // Seen on a light background as on a dark one.
    let light = ((ground >> 16) & 0xff) + ((ground >> 8) & 0xff) + (ground & 0xff) > 382;
    let ink = if light { [0; 3] } else { [255; 3] };
    let left = width.saturating_sub(long) / 2;
    let along = (waited - PATIENCE).as_secs_f64() / CROSSING % 1.0;
    let piece = long as f64 / 3.0;
    let from = along * (long as f64 + piece) - piece;
    for x in 0..long {
        let on = (from..from + piece).contains(&(x as f64));
        for y in 0..thick {
            put(
                left + x,
                top + side + gap + y,
                ink,
                if on { 140 } else { 30 },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: PhysicalSize<u32> = PhysicalSize {
        width: 200,
        height: 200,
    };

    fn drawn(size: PhysicalSize<u32>, ms: u64) -> Vec<u32> {
        let icon = RgbaImage::from_pixel(96, 96, image::Rgba([255, 0, 0, 255]));
        let mut pixels = vec![0; (size.width * size.height) as usize];
        compose(
            &mut pixels,
            size,
            1.0,
            Some(&icon),
            Duration::from_millis(ms),
        );
        pixels
    }

    #[test]
    fn shows_nothing_of_a_short_start() {
        assert!(drawn(SIZE, 100).iter().all(|pixel| *pixel == 0xffffff));
    }

    #[test]
    fn shows_the_icon_in_the_middle_and_a_bar_that_moves() {
        let early = drawn(SIZE, 700);
        let at = |x: usize, y: usize| early[y * 200 + x];
        assert_eq!(at(100, 80), 0xff0000);
        assert_eq!(at(20, 80), 0xffffff);
        assert_ne!(early, drawn(SIZE, 900));
    }

    #[test]
    fn stays_in_a_window_too_small_for_it() {
        for (width, height) in [(10, 10), (1, 300), (300, 1)] {
            drawn(PhysicalSize { width, height }, 700);
        }
    }

    #[test]
    fn mixes_a_colour_over_another() {
        assert_eq!(mix(0x102030, [255; 3], 255), 0xffffff);
        assert_eq!(mix(0x102030, [255; 3], 0), 0x102030);
        assert_eq!(mix(0, [255, 0, 100], 128), 0x800032);
    }
}
