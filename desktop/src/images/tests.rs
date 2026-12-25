use image::{ImageFormat as Format, Rgba};
use serde_json::json;

use super::*;

fn png(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    RgbaImage::from_fn(w, h, |x, y| Rgba(pixel(x, y)))
        .write_to(&mut out, Format::Png)
        .unwrap();
    out.into_inner()
}

fn key(fit: Fit, size: (u32, u32)) -> Key {
    Key {
        src: "asset:test".to_owned(),
        fit,
        size,
        tag: 0,
    }
}

fn plain(w: u32, h: u32) -> Decoded {
    decode(&png(w, h, |_, _| [255; 4]), &key(Fit::Whole, (0, 0))).unwrap()
}

fn props(value: Value) -> Props {
    Props::read(&value)
}

#[test]
fn decodes_what_the_view_shows_and_no_more() {
    let source = png(400, 200, |_, _| [9; 4]);
    let size = |fit, size| {
        let image = decode(&source, &key(fit, size)).unwrap();
        assert_eq!(image.natural, [400, 200]);
        (image.data.width, image.data.height)
    };
    assert_eq!(size(Fit::Cover, (100, 100)), (200, 100));
    assert_eq!(size(Fit::Contain, (100, 100)), (100, 50));
    assert_eq!(size(Fit::Fill, (100, 100)), (200, 100));
    assert_eq!(size(Fit::None, (100, 100)), (400, 200));
    // Never more than the source has.
    assert_eq!(size(Fit::Cover, (4000, 4000)), (400, 200));
}

#[test]
fn a_photo_is_shrunk_then_turned_as_its_camera_was_held() {
    // Red on its left half; EXIF 6: a quarter turn clockwise puts it on top.
    let mut jpeg = Cursor::new(Vec::new());
    image::RgbImage::from_fn(800, 400, |x, _| {
        image::Rgb(if x < 400 { [255, 0, 0] } else { [0, 0, 255] })
    })
    .write_to(&mut jpeg, Format::Jpeg)
    .unwrap();
    let mut source = jpeg.into_inner();
    let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    source.splice(2..2, exif.iter().copied());
    let photo = decode(&source, &key(Fit::Contain, (50, 100))).unwrap();
    assert_eq!(photo.natural, [400, 800]);
    assert_eq!((photo.data.width, photo.data.height), (50, 100));
    let pixels = photo.data.data.data();
    let (top, bottom) = (&pixels[..4], &pixels[pixels.len() - 4..]);
    assert!(top[0] > 240 && top[2] < 15, "{top:?}");
    assert!(bottom[2] > 240 && bottom[0] < 15, "{bottom:?}");
}

#[test]
fn a_transparent_colour_does_not_bleed() {
    // Red that cannot be seen beside opaque white.
    let source = png(2, 1, |x, _| if x == 0 { [255, 0, 0, 0] } else { [255; 4] });
    let image = decode(&source, &key(Fit::Fill, (1, 1))).unwrap();
    let pixel = image.data.data.data();
    assert_eq!((pixel[0], pixel[1]), (pixel[1], pixel[3]), "{pixel:?}");
}

#[test]
fn refuses_what_is_no_image() {
    let mut cut = png(50, 50, |x, y| [x as u8, y as u8, 7, 255]);
    cut.truncate(cut.len() / 2);
    for source in [&b""[..], b"<svg/>", &cut] {
        assert!(decode(source, &key(Fit::Fill, (9, 9))).is_err());
    }
    // A header that claims 60,000 × 60,000 is not believed.
    let mut bomb = png(1, 1, |_, _| [0; 4]);
    bomb[16..20].copy_from_slice(&60_000_u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&60_000_u32.to_be_bytes());
    assert!(decode(&bomb, &key(Fit::Fill, (9, 9))).is_err());
}

#[test]
fn fits_as_css_does() {
    let image = plain(40, 20);
    let corners = |value: Value| {
        let (part, to_view) = props(value).place(&image, 100.0, 100.0).unwrap();
        let on = to_view.transform_rect_bbox(part);
        [on.x0, on.y0, on.x1, on.y1].map(f64::round)
    };
    assert_eq!(corners(json!({})), [0.0, 0.0, 100.0, 100.0]);
    assert_eq!(
        corners(json!({ "fit": "contain" })),
        [0.0, 25.0, 100.0, 75.0]
    );
    assert_eq!(
        corners(json!({ "fit": "cover" })),
        [-50.0, 0.0, 150.0, 100.0]
    );
    assert_eq!(corners(json!({ "fit": "none" })), [30.0, 40.0, 70.0, 60.0]);
    assert_eq!(
        corners(json!({ "fit": "scale-down" })),
        [30.0, 40.0, 70.0, 60.0]
    );
}

#[test]
fn a_view_box_shows_its_part_alone() {
    let image = plain(40, 20);
    for view_box in ["xywh 10 0 20 20", "inset 0 10 0 10"] {
        let (part, to_view) = props(json!({ "viewBox": view_box, "fit": "contain" }))
            .place(&image, 60.0, 80.0)
            .unwrap();
        assert_eq!(part, Rect::new(10.0, 0.0, 30.0, 20.0));
        let on = to_view.transform_rect_bbox(part);
        assert_eq!(on, Rect::new(0.0, 10.0, 60.0, 70.0));
    }
    for empty in ["xywh 50 0 9 9", "inset 0 30 0 30"] {
        let props = props(json!({ "viewBox": empty }));
        assert!(props.place(&image, 60.0, 80.0).is_none(), "{empty}");
    }
}

/// `Images` whose jobs come to the test instead of the workers.
fn watched() -> (Images, Receiver<Key>) {
    let (jobs, queue) = channel();
    let images = Images {
        jobs: Some(jobs),
        ..Images::default()
    };
    (images, queue)
}

#[test]
fn one_load_serves_every_view_and_a_larger_one_loads_again() {
    let (mut images, queue) = watched();
    let props = props(json!({ "src": "asset:a", "fit": "cover" }));
    for tag in [1, 2] {
        assert!(images.show(tag, &props, (10, 10)).is_none());
        assert!(images.show(tag, &props, (12, 12)).is_none());
    }
    let asked: Vec<Key> = queue.try_iter().collect();
    assert_eq!(asked.len(), 1);
    images.loaded(&asked[0], Ok(plain(10, 10)));
    assert!(images.show(1, &props, (10, 10)).is_some());
    assert!(images.show(2, &props, (5, 5)).is_some());
    assert_eq!(queue.try_iter().count(), 0);
    // Grown: it shows what it has while the larger one loads, or fails.
    assert!(images.show(1, &props, (20, 20)).is_some());
    let larger = queue.try_recv().unwrap();
    images.loaded(&larger, Err("gone".to_owned()));
    assert!(images.show(1, &props, (20, 20)).is_some());
    // And a failure is not asked again at every frame.
    assert_eq!(queue.try_iter().count(), 0);
}

#[test]
fn what_leaves_the_screen_stays_in_a_bounded_cache() {
    let (mut images, queue) = watched();
    let props = |n: usize| props(json!({ "src": format!("asset:{n}") }));
    for n in 0..4 {
        images.show(n as i32 + 1, &props(n), (100, 100));
        images.loaded(&queue.try_recv().unwrap(), Ok(plain(100, 100)));
        images.frame_done();
    }
    images.frame_done();
    assert!(images.shown.is_empty());
    images.trim(100 * 100 * 4 * 2);
    // The last two are found at once, the first is loaded again.
    assert!(images.show(9, &props(3), (100, 100)).is_some());
    assert!(images.show(8, &props(0), (100, 100)).is_none());
    assert_eq!(queue.try_iter().count(), 1);
}

#[test]
fn bytes_go_with_their_view() {
    let (mut images, queue) = watched();
    let props = props(json!({ "src": "bytes:1" }));
    put(77, png(3, 3, |_, _| [1; 4]));
    images.show(77, &props, (3, 3));
    let key = queue.try_recv().unwrap();
    let image = load(&key);
    images.loaded(&key, image);
    assert!(images.show(77, &props, (3, 3)).is_some());
    images.release(77);
    assert!(images.cache.is_empty() && load(&key).is_err());
    // Decoded just before the view went, delivered after.
    images.loaded(&key, Ok(plain(3, 3)));
    assert!(images.cache.is_empty());
}

/// A GIF of plain frames, each its colour and how long it lasts, in ms.
fn gif(frames: &[([u8; 4], u32)], repeat: Option<u16>) -> Vec<u8> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let mut out = Vec::new();
    let mut encoder = GifEncoder::new(&mut out);
    let repeat = repeat.map_or(Repeat::Infinite, Repeat::Finite);
    encoder.set_repeat(repeat).unwrap();
    for (color, ms) in frames {
        let pixels = RgbaImage::from_pixel(8, 8, Rgba(*color));
        let delay = image::Delay::from_numer_denom_ms(*ms, 1);
        let frame = image::Frame::from_parts(pixels, 0, 0, delay);
        encoder.encode_frame(frame).unwrap();
    }
    drop(encoder);
    out
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// The colours a reel shows in `ms`, taken as a window draws.
fn watch(reel: &mut Reel, ms: u64) -> Vec<[u8; 4]> {
    let mut seen: Vec<[u8; 4]> = Vec::new();
    let from = std::time::Instant::now();
    while from.elapsed() < Duration::from_millis(ms) {
        let color = <[u8; 4]>::try_from(&reel.frame().data.data.data()[..4]).unwrap();
        if seen.last() != Some(&color) {
            seen.push(color);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    seen
}

#[test]
fn a_gif_plays_over_and_over_at_the_size_of_its_view() {
    let source = gif(&[(RED, 40), (BLUE, 40)], None);
    let still = Arc::new(decode(&source, &key(Fit::Fill, (4, 4))).unwrap());
    let mut reel = Reel::start(&still).unwrap();
    let seen = watch(&mut reel, 1500);
    assert!(seen.len() >= 4, "{seen:?}");
    assert_eq!(seen[..3], [RED, BLUE, RED]);
    let frame = reel.frame();
    assert_eq!((frame.data.width, frame.natural), (4, [8, 8]));
}

#[test]
fn a_gif_that_plays_once_stays_on_its_last_frame() {
    let source = gif(&[(RED, 30), (BLUE, 30)], Some(0));
    let still = Arc::new(decode(&source, &key(Fit::Fill, (8, 8))).unwrap());
    let mut reel = Reel::start(&still).unwrap();
    assert_eq!(watch(&mut reel, 600), [RED, BLUE]);
    // Once more.
    let source = gif(&[(RED, 30), (BLUE, 30)], Some(1));
    let still = Arc::new(decode(&source, &key(Fit::Fill, (8, 8))).unwrap());
    let mut reel = Reel::start(&still).unwrap();
    assert_eq!(watch(&mut reel, 800), [RED, BLUE, RED, BLUE]);
}

#[test]
fn only_what_is_animated_has_a_reel() {
    let still = Arc::new(plain(8, 8));
    assert!(still.source.is_none() && Reel::start(&still).is_none());
}

#[test]
fn a_view_plays_its_gif_and_lets_go_of_it_off_screen() {
    let mut images = Images::default();
    let props = props(json!({ "src": "asset:test", "fit": "fill" }));
    let _ = images.show(1, &props, (8, 8));
    let key = Key {
        size: (8, 8),
        ..key(Fit::Fill, (8, 8))
    };
    let decoded = decode(&gif(&[(RED, 20), (BLUE, 20)], None), &key);
    images.loaded(&key, decoded);
    let first = images.show(1, &props, (8, 8)).unwrap();
    let slot = |images: &Images| images.shown[&1].reel.is_some();
    assert!(slot(&images));
    let from = std::time::Instant::now();
    while Arc::ptr_eq(&first, &images.show(1, &props, (8, 8)).unwrap()) {
        assert!(from.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    images.frame_done();
    // A frame it is not drawn in.
    images.frame_done();
    assert!(!images.shown.contains_key(&1));
}
