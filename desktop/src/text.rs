//! Text: orbit-host's run encoding, measured and laid out with parley.
//!
//! Sizes are CSS px, laid out unscaled: the window's scale factor is applied
//! when the glyphs are drawn, so a layout holds whatever the screen.
//! Each thread has its own fonts: JS measures while the window draws.

use std::cell::RefCell;
use std::ops::Range;

use parley::{
    Affinity, Alignment, AlignmentOptions, Cursor, FontContext, FontFamily, FontStyle, FontWeight,
    GenericFamily, Layout, LayoutContext, LineHeight, Selection, StyleProperty,
};

use crate::scene::Reader;

/// A run's colour, ARGB.
pub type Ink = [u8; 4];

thread_local! {
    static CONTEXTS: RefCell<(FontContext, LayoutContext<Ink>)> =
        RefCell::new((FontContext::new(), LayoutContext::new()));
}

/// The systems' own names first: what they call `monospace` is dated (Courier
/// on macOS), or missing.
pub const MONOSPACED: &str = "Menlo, Consolas, monospace, DejaVu Sans Mono";

/// The family orbit tells a text or a field: one of the app's `@font-face`,
/// or a generic one (`sans-serif`, `serif`, `monospace`); empty, system-ui.
pub fn family(name: &str) -> FontFamily<'static> {
    match name {
        "" | "sans-serif" => FontFamily::from(GenericFamily::SystemUi),
        "serif" => FontFamily::from(GenericFamily::Serif),
        "monospace" => FontFamily::from(MONOSPACED),
        // Then the system's, for what the app's font has no glyph for.
        own => FontFamily::Source(format!("\"{}\", system-ui", own.replace('"', "")).into()),
    }
}

/// This thread's fonts, for what lays text out by itself (field.rs).
pub fn with_contexts<T>(act: impl FnOnce(&mut FontContext, &mut LayoutContext<Ink>) -> T) -> T {
    CONTEXTS.with(|contexts| {
        let (fonts, layouts) = &mut *contexts.borrow_mut();
        act(fonts, layouts)
    })
}

struct Run<'a> {
    color: u32,
    size: f32,
    flags: i32,
    /// One of the app's `@font-face`, or a system family; empty: system-ui.
    family: &'a str,
    /// Added after each letter, in dp.
    letter_spacing: f32,
    len: usize,
}

pub fn argb(color: u32) -> Ink {
    color.to_be_bytes()
}

/// The text of encoded runs, without its styles.
pub fn plain(encoded: &[u8]) -> String {
    let mut text = String::new();
    let mut read = || {
        let mut r = Reader::new(encoded);
        r.u8()?;
        r.f32()?;
        for _ in 0..r.i32()? {
            r.i32()?;
            r.f32()?;
            r.i32()?;
            r.str()?;
            r.f32()?;
            text.push_str(r.str()?);
        }
        Some(())
    };
    read();
    text
}

/// Lay out encoded runs no wider than `max_width`, nor narrower than the
/// widest word (CSS min-content). Without a `max_width`, on natural lines.
/// None for a malformed encoding.
fn build(encoded: &[u8], max_width: f32) -> Option<Layout<Ink>> {
    let mut r = Reader::new(encoded);
    let align = r.u8()?;
    let line_height = r.f32()?;
    let count = r.i32()?;
    let mut text = String::new();
    let mut runs = Vec::new();
    for _ in 0..count {
        let (color, size, flags) = (r.i32()? as u32, r.f32()?, r.i32()?);
        let (family, letter_spacing) = (r.str()?, r.f32()?);
        let part = r.str()?;
        text.push_str(part);
        runs.push(Run {
            color,
            size,
            flags,
            family,
            letter_spacing,
            len: part.len(),
        });
    }
    let mut layout = with_contexts(|fonts, layouts| {
        let mut builder = layouts.ranged_builder(fonts, &text, 1.0, false);
        builder.push_default(StyleProperty::FontFamily(FontFamily::from(
            GenericFamily::SystemUi,
        )));
        if line_height > 0.0 {
            builder.push_default(LineHeight::Absolute(line_height));
        }
        // A line is at least as tall as the default size makes it: the text's
        // own, not parley's.
        if let Some(first) = runs.first() {
            builder.push_default(StyleProperty::FontSize(first.size));
        }
        let mut at = 0;
        for run in &runs {
            let range = at..at + run.len;
            at = range.end;
            builder.push(StyleProperty::FontSize(run.size), range.clone());
            builder.push(StyleProperty::Brush(argb(run.color)), range.clone());
            builder.push(StyleProperty::FontFamily(family(run.family)), range.clone());
            if run.letter_spacing != 0.0 {
                builder.push(
                    StyleProperty::LetterSpacing(run.letter_spacing),
                    range.clone(),
                );
            }
            let weight = FontWeight::new((run.flags >> 4 & 0x3ff) as f32);
            builder.push(StyleProperty::FontWeight(weight), range.clone());
            if run.flags & 2 != 0 {
                builder.push(StyleProperty::FontStyle(FontStyle::Italic), range.clone());
            }
            if run.flags & 4 != 0 {
                builder.push(StyleProperty::Underline(true), range.clone());
            }
            if run.flags & 8 != 0 {
                builder.push(StyleProperty::Strikethrough(true), range);
            }
        }
        builder.build(&text)
    });
    let limit = max_width
        .is_finite()
        .then(|| max_width.max(layout.calculate_content_widths().min.ceil()));
    // Read as the lines are broken: set after, it changes nothing.
    let align = match align {
        1 => Alignment::Center,
        2 => Alignment::End,
        _ => Alignment::Start,
    };
    layout.set_alignment(align, AlignmentOptions::default());
    layout.break_all_lines(limit);
    Some(layout)
}

/// The size of encoded runs under a maximum width, for taffy.
pub fn measure(encoded: &[u8], max_width: f32) -> (f32, f32) {
    match build(encoded, max_width) {
        // Rounded up: a box a fraction narrower than its text would wrap it.
        Some(layout) => (layout.width().ceil(), layout.height().ceil()),
        None => (0.0, 0.0),
    }
}

/// `orbit_host::MeasureFn`.
pub extern "C" fn measure_c(spans: *const u8, len: usize, max_width: f32) -> u64 {
    let size = std::panic::catch_unwind(|| {
        // SAFETY: orbit-host passes a live slice's pointer and length.
        let encoded = unsafe { std::slice::from_raw_parts(spans, len) };
        measure(encoded, max_width)
    });
    let (w, h) = size.unwrap_or((0.0, 0.0));
    (u64::from(w.to_bits()) << 32) | u64::from(h.to_bits())
}

/// Encoded runs as a view `width` wide draws them.
pub fn layout(encoded: &[u8], width: f32) -> Option<Layout<Ink>> {
    build(encoded, width)
}

/// Between which bytes a point is.
pub fn byte_at(layout: &Layout<Ink>, x: f32, y: f32) -> usize {
    Cursor::from_point(layout, x, y).index()
}

/// The bytes of the word at a point.
pub fn word_at(layout: &Layout<Ink>, x: f32, y: f32) -> Range<usize> {
    Selection::word_from_point(layout, x, y).text_range()
}

/// Where some bytes of a text are: a box for each line, x, y, width, height.
pub fn boxes(layout: &Layout<Ink>, range: Range<usize>) -> Vec<[f32; 4]> {
    let at = |byte| Cursor::from_byte_index(layout, byte, Affinity::Downstream);
    let end = Cursor::from_byte_index(layout, range.end, Affinity::Upstream);
    Selection::new(at(range.start), end)
        .geometry(layout)
        .into_iter()
        .map(|(b, line)| {
            // Without the space the line wraps at.
            let end = layout.get(line).map_or(b.x1, |line| {
                let m = line.metrics();
                f64::from(m.offset + m.advance - m.hanging_advance)
            });
            [b.x0, b.y0, b.x1.min(end) - b.x0, b.height()].map(|v| v as f32)
        })
        .filter(|[_, _, width, _]| *width > 0.0)
        .collect()
}

/// One style as orbit-host encodes it, for what the host does not encode
/// itself (a field's placeholder).
pub fn encode(text: &str, color: u32, size: f32, weight: i32, align: u8) -> Vec<u8> {
    let mut out = vec![align];
    out.extend_from_slice(&0f32.to_le_bytes());
    out.extend_from_slice(&1i32.to_le_bytes());
    out.extend_from_slice(&color.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&(weight << 4).to_le_bytes());
    // No family of its own (system-ui), no letter spacing.
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0f32.to_le_bytes());
    out.extend_from_slice(&(text.len() as i32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_wraps_when_narrower_than_its_natural_width() {
        let text = encode("the quick brown fox jumps", 0xff00_0000, 16.0, 400, 0);
        let (natural, one_line) = measure(&text, f32::INFINITY);
        assert!(natural > 100.0 && one_line > 0.0);
        let (w, h) = measure(&text, natural / 2.0);
        assert!(w <= (natural / 2.0).ceil());
        assert!(h >= one_line * 2.0 - 1.0);
        // The measured box holds the text on as many lines.
        assert_eq!(layout(&text, natural).unwrap().len(), 1);
    }

    #[test]
    fn a_text_is_aligned_in_the_width_it_is_given() {
        let start = |align| {
            let laid = layout(&encode("a", 0xff00_0000, 16.0, 400, align), 100.0).unwrap();
            let line = laid.lines().next().unwrap();
            let first = line.items().next();
            let Some(parley::PositionedLayoutItem::GlyphRun(run)) = first else {
                panic!("no glyph");
            };
            run.offset()
        };
        assert_eq!(start(0), 0.0);
        assert!((40.0..50.0).contains(&start(1)));
        assert!(start(2) > 85.0);
    }

    #[test]
    fn a_text_is_never_narrower_than_its_widest_word() {
        let text = encode("a incomprehensibilities", 0xff00_0000, 16.0, 400, 0);
        assert!(measure(&text, 0.0).0 > 100.0);
    }

    #[test]
    fn a_line_is_as_tall_as_its_own_size_makes_it() {
        let height = |size| measure(&encode("a", 0xff00_0000, size, 400, 0), f32::INFINITY).1;
        assert!(height(8.0) < height(12.0) && height(12.0) < height(16.0));
    }

    #[test]
    fn a_truncated_encoding_measures_nothing() {
        let text = encode("hello", 0xff00_0000, 16.0, 400, 0);
        assert_eq!(measure(&text[..text.len() - 2], 100.0), (0.0, 0.0));
    }
}
