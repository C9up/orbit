//! The mounted views, drawn into a vello scene.

use parley::{BoundingBox, Layout, PositionedLayoutItem};
use vello::kurbo::{
    Affine, BezPath, Rect, RoundedRect, RoundedRectRadii, Shape as _, Stroke, Vec2,
};
use vello::peniko::{BlendMode, Color, Fill, ImageBrush, ImageQuality};
use vello::{Glyph, Scene as Canvas};

use crate::field::Field;
use crate::finish::Shown;
use crate::images::{Decoded, Props};
use crate::menu::{Act, Menu};
use crate::menubar::{self, Bar};
use crate::scene::{Kind, Scene, View};
use crate::text;
use crate::text::Ink;

fn color(argb: u32) -> Color {
    let [a, r, g, b] = argb.to_be_bytes();
    Color::from_rgba8(r, g, b, a)
}

const fn is_clear(argb: u32) -> bool {
    argb >> 24 == 0
}

/// How dark a pressed view gets: the ripple's stand-in.
const PRESSED: Color = Color::from_rgba8(0, 0, 0, 24);
const SELECTION: Color = Color::from_rgba8(59, 130, 246, 90);
const MENU_SHADOW: Color = Color::from_rgba8(0, 0, 0, 70);
const RING: Color = Color::from_rgb8(37, 99, 235);
const THUMB: Color = Color::from_rgba8(120, 120, 120, 140);
const WRONG: Color = Color::from_rgba8(239, 68, 68, 255);
const THUMB_HELD: Color = Color::from_rgba8(120, 120, 120, 220);

/// Draw the tree at `scale` device px per dp, for a surface `width` × `height` px.
/// From dp under what is `top` high to the window's px.
pub fn from_top(scale: f64, top: f32) -> Affine {
    Affine::scale(scale) * Affine::translate((0.0, f64::from(top)))
}

pub fn paint(scene: &mut Scene, canvas: &mut Canvas, from: Affine, width: f64, height: f64) {
    canvas.reset();
    scene.frame += 1;
    if let Some(root) = scene.root {
        let window = Rect::new(0.0, 0.0, width, height);
        paint_view(scene, canvas, root, from, window);
    }
    scene.images.frame_done();
}

/// The menu bar, above the app.
pub fn paint_bar(bar: &Bar, canvas: &mut Canvas, from: Affine, width: f64) {
    let height = f64::from(menubar::HEIGHT);
    let at = from * Affine::translate((0.0, -height));
    let shape = Rect::new(0.0, 0.0, width, height);
    let ground = color(bar.colors.background);
    canvas.fill(Fill::NonZero, at, ground, None, &shape);
    let line = Rect::new(0.0, height - 1.0, width, height);
    canvas.fill(Fill::NonZero, at, color(bar.colors.border), None, &line);
    for (index, title) in bar.titles.iter().enumerate() {
        let left = f64::from(title.left);
        if bar.open.or(bar.over) == Some(index) {
            let right = left + f64::from(title.width);
            let on = Rect::new(left, 3.0, right, height - 4.0).to_rounded_rect(4.0);
            canvas.fill(Fill::NonZero, at, color(bar.colors.chosen), None, &on);
        }
        if let Some(text) = &title.text {
            let middle = (height - 1.0 - f64::from(text.height())) / 2.0;
            let place = Affine::translate((left + f64::from(Bar::SIDE), middle));
            paint_text(canvas, text, at * place);
        }
    }
}

/// A menu, over everything.
pub fn paint_menu(menu: &Menu, canvas: &mut Canvas, from: Affine) {
    let [x, y, w, h] = menu.area.map(f64::from);
    let at = from * Affine::translate((x, y));
    let bounds = Rect::new(0.0, 0.0, w, h);
    let shadow = bounds + Vec2::new(0.0, 4.0);
    canvas.draw_blurred_rounded_rect(at, shadow, MENU_SHADOW, 6.0, 6.0);
    let shape = bounds.to_rounded_rect(6.0);
    canvas.fill(
        Fill::NonZero,
        at,
        color(menu.colors.background),
        None,
        &shape,
    );
    let edge = bounds.inset(-0.5).to_rounded_rect(5.5);
    let border = color(menu.colors.border);
    canvas.stroke(&Stroke::new(1.0), at, border, None, &edge);
    let (row, side) = (f64::from(Menu::ROW), f64::from(Menu::SIDE));
    let mut end = 0.0;
    for (index, item) in menu.items.iter().enumerate() {
        let top = f64::from(item.top);
        if index > 0 && top > end {
            let line = Rect::new(side, 0.0, w - side, 1.0) + Vec2::new(0.0, (end + top) / 2.0);
            canvas.fill(Fill::NonZero, at, border, None, &line);
        }
        end = top + row;
        if menu.chosen == Some(index) {
            let chosen = Rect::new(4.0, top, w - 4.0, end).to_rounded_rect(4.0);
            canvas.fill(Fill::NonZero, at, color(menu.colors.chosen), None, &chosen);
        }
        let write = |canvas: &mut Canvas, text: &Layout<Ink>, x: f64| {
            let middle = top + (row - f64::from(text.height())) / 2.0;
            paint_text(canvas, text, at * Affine::translate((x, middle)));
        };
        if let Some(text) = &item.text {
            write(canvas, text, f64::from(menu.indent));
        }
        if let Some(text) = &item.shortcut {
            write(canvas, text, w - side - f64::from(text.width()));
        }
        let entry = &item.entry;
        let ink = color(if entry.enabled {
            menu.colors.ink
        } else {
            menu.colors.faint
        });
        let middle = top + row / 2.0;
        let mut sign = |points: [(f64, f64); 3]| {
            let mut path = BezPath::new();
            path.move_to(points[0]);
            path.line_to(points[1]);
            path.line_to(points[2]);
            canvas.stroke(&Stroke::new(1.5), at, ink, None, &path);
        };
        if entry.checked == Some(true) {
            sign([
                (side, middle),
                (side + 3.5, middle + 3.5),
                (side + 10.0, middle - 4.0),
            ]);
        }
        if entry.act == Act::More {
            let x = w - side - 4.0;
            sign([(x, middle - 4.0), (x + 4.0, middle), (x, middle + 4.0)]);
        }
    }
}

/// `visible` is what clips have left of the window, in device px.
fn paint_view(scene: &mut Scene, canvas: &mut Canvas, tag: i32, parent: Affine, visible: Rect) {
    // Taken out of the map while its children draw, and put back.
    let Some(mut view) = scene.views.remove(&tag) else {
        return;
    };
    let focus = (scene.focus == Some(tag)).then_some(scene.caret);
    paint_taken(scene, canvas, tag, &mut view, focus, parent, visible);
    if focus.is_some() && scene.ring {
        paint_ring(canvas, &view, parent);
    }
    scene.views.insert(tag, view);
}

/// From a view's own space to the window's.
pub fn place(view: &View, shown: &Shown, parent: Affine) -> Affine {
    let [x, y, w, h] = view.frame.map(f64::from);
    let (dx, dy) = view.animated.translate;
    let [shift_x, shift_y] = shown.shift;
    let mut at =
        parent * Affine::translate((x + f64::from(dx + shift_x), y + f64::from(dy + shift_y)));
    let middle = (w / 2.0, h / 2.0);
    let scale = view.animated.scale * shown.scale;
    if scale != 1.0 {
        at *= Affine::scale_about(f64::from(scale), middle);
    }
    if shown.turn != 0.0 {
        at *= Affine::rotate_about(f64::from(shown.turn).to_radians(), middle);
    }
    at
}

/// A view's corners, made smaller together when two do not fit on a side.
fn radii_of(view: &View) -> RoundedRectRadii {
    let [w, h] = [view.frame[2], view.frame[3]];
    let own = view.playing.as_ref().and_then(|playing| playing.corners());
    let [a, b, c, d] = own.unwrap_or([view.look.radius; 4]);
    let fits = [(w, a + b), (w, d + c), (h, a + d), (h, b + c)]
        .into_iter()
        .filter(|(side, both)| both > side)
        .map(|(side, both)| side / both)
        .fold(1.0, f32::min);
    let [a, b, c, d] = [a, b, c, d].map(|radius| f64::from(radius * fits));
    RoundedRectRadii::new(a, b, c, d)
}

/// The corners of a box `gap` further out; a square one stays square.
fn grown(radii: RoundedRectRadii, gap: f64) -> RoundedRectRadii {
    let grow = |radius: f64| {
        if radius > 0.0 {
            (radius + gap).max(0.0)
        } else {
            0.0
        }
    };
    RoundedRectRadii::new(
        grow(radii.top_left),
        grow(radii.top_right),
        grow(radii.bottom_right),
        grow(radii.bottom_left),
    )
}

fn paint_taken(
    scene: &mut Scene,
    canvas: &mut Canvas,
    tag: i32,
    view: &mut View,
    focus: Option<bool>,
    parent: Affine,
    visible: Rect,
) {
    let [_, _, w, h] = view.frame.map(f64::from);
    let animated = view.animated;
    let shown = view.shown();
    let look = shown.look;
    let opacity = animated.opacity.unwrap_or(look.opacity);
    if !animated.visible || opacity <= 0.0 {
        return;
    }
    let at = place(view, &shown, parent);
    let bounds = Rect::new(0.0, 0.0, w, h);
    let radii = radii_of(view);
    let shape = bounds.to_rounded_rect(radii);
    let clips = view.effects.clip || view.kind == Kind::Scroll;
    // `sr-only`: a text for screen readers, clipped to a pixel.
    if clips && w <= 1.0 && h <= 1.0 {
        return;
    }
    let [shadow_x, shadow_y, blur, spread] = shown.shadow.map(f64::from);
    // Outside what shows, a leaf or a box that clips draws nothing; any other
    // box may hold a child that overflows it.
    let reach = blur + spread.abs() + shadow_x.abs().max(shadow_y.abs()) + 1.0;
    // `hidden` lays a view and all it holds out in no space: a text would still
    // have its glyphs there.
    let laid_out = w > 0.0 || h > 0.0;
    let on_screen = laid_out
        && at
            .transform_rect_bbox(bounds.inflate(reach, reach))
            .overlaps(visible);
    if !on_screen && (clips || view.children.is_empty()) {
        return;
    }

    let layered = opacity < 1.0;
    if layered {
        canvas.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            opacity,
            Affine::IDENTITY,
            &visible,
        );
    }
    if on_screen {
        if let Some(playing) = &mut view.playing {
            playing.painted = scene.frame;
        }
        if !is_clear(shown.shadow_color) {
            paint_shadow(canvas, &shown, at, shape);
        }
        if !is_clear(look.background) {
            canvas.fill(Fill::NonZero, at, color(look.background), None, &shape);
        }
        if let Some(ramp) = &view.gradient {
            canvas.fill(Fill::NonZero, at, &ramp.over(w, h), None, &shape);
        }
        if let Some(props) = &view.image {
            // In device px, whatever scales the view.
            let [a, b, c, d, _, _] = at.as_coeffs();
            let px = |dp: f64, x: f64, y: f64| (dp * x.hypot(y) - 0.01).ceil().max(0.0) as u32;
            let size = (px(w, a, b), px(h, c, d));
            if let Some(image) = scene.images.show(tag, props, size) {
                paint_image(canvas, props, &image, at, shape);
            }
        }
        let edges = view.playing.as_ref().and_then(|playing| playing.edges());
        if let Some(edges) = edges.filter(|_| !is_clear(look.border_color)) {
            paint_edges(canvas, edges, look.border_color, at, shape);
        }
        let [top, right, bottom, left] = look.border_widths.map(f64::from);
        let widest = top.max(right).max(bottom).max(left);
        if edges.is_none() && widest > 0.0 && !is_clear(look.border_color) {
            if top == right && right == bottom && bottom == left {
                let inner = bounds.inset(-top / 2.0);
                canvas.stroke(
                    &Stroke::new(top),
                    at,
                    color(look.border_color),
                    None,
                    &inner.to_rounded_rect(grown(radii, -top / 2.0)),
                );
            } else {
                // Sides of their own widths: the band between the box's edge
                // and what is inside its border.
                let mut band = shape.to_path(0.1);
                let inside = Rect::new(left, top, w - right, h - bottom);
                if inside.width() > 0.0 && inside.height() > 0.0 {
                    let inner = inside.to_rounded_rect(grown(radii, -widest));
                    band.extend(inner.path_elements(0.1));
                }
                canvas.fill(Fill::EvenOdd, at, color(look.border_color), None, &band);
            }
        }
        match view.kind {
            Kind::Text => {
                for run in view.children.iter().filter_map(|run| scene.views.get(run)) {
                    paint_mark(canvas, run, at);
                }
                let picked = scene.picked_of(tag);
                let [left, top, ..] = view.inset.map(f64::from);
                let inside = at * Affine::translate((left, top));
                if let Some(layout) = view.text() {
                    let boxes = picked.map(|range| text::boxes(layout, range));
                    for [x, y, w, h] in boxes.unwrap_or_default() {
                        let [x, y, w, h] = [x, y, w, h].map(f64::from);
                        let area = Rect::new(x, y, x + w, y + h);
                        canvas.fill(Fill::NonZero, inside, SELECTION, None, &area);
                    }
                    paint_text(canvas, layout, inside);
                }
            }
            Kind::Input => {
                if let Some(field) = &mut view.field {
                    field.arrange(view.frame[2], view.frame[3]);
                    paint_field(canvas, field, focus, at);
                }
            }
            Kind::Vector => paint_drawing(canvas, view, at),
            Kind::View | Kind::Scroll | Kind::Image | Kind::Run => {}
        }
    }
    if !view.children.is_empty() {
        let mut visible = visible;
        if clips {
            visible = visible.intersect(at.transform_rect_bbox(bounds));
            canvas.push_clip_layer(Fill::NonZero, at, &shape);
        }
        let inside = at * Affine::translate((0.0, -f64::from(view.scroll)));
        for child in scene.stacked(view).iter() {
            paint_view(scene, canvas, *child, inside, visible);
        }
        if let Some(thumb) = scene.thumb_of(tag, view) {
            let held = scene.grip == Some(tag);
            let ink = if held { THUMB_HELD } else { THUMB };
            let shape = thumb.to_rounded_rect(thumb.width() / 2.0);
            canvas.fill(Fill::NonZero, at, ink, None, &shape);
        }
        if clips {
            canvas.pop_layer();
        }
    }
    if view.pressed && view.kind != Kind::Run {
        canvas.fill(Fill::NonZero, at, PRESSED, None, &shape);
    }
    if layered {
        canvas.pop_layer();
    }
}

fn paint_image(
    canvas: &mut Canvas,
    props: &Props,
    image: &Decoded,
    at: Affine,
    shape: RoundedRect,
) {
    let bounds = shape.rect();
    let Some((part, to_view)) = props.place(image, bounds.width(), bounds.height()) else {
        return;
    };
    let quality = if props.smooth {
        ImageQuality::Medium
    } else {
        ImageQuality::Low
    };
    let brush = ImageBrush::new(image.data.clone()).with_quality(quality);
    let on = to_view.transform_rect_bbox(part);
    let inside = on.intersect(bounds) == on;
    let clips = !inside || !shape.radii().as_single_radius().is_some_and(|r| r == 0.0);
    if clips {
        canvas.push_clip_layer(Fill::NonZero, at, &shape);
    }
    canvas.fill(Fill::NonZero, at * to_view, &brush, None, &part);
    if clips {
        canvas.pop_layer();
    }
}

/// Borders of several widths: what is in the box and not within them.
fn paint_edges(canvas: &mut Canvas, edges: [f32; 4], ink: u32, at: Affine, shape: RoundedRect) {
    let [top, right, bottom, left] = edges.map(f64::from);
    // Past the box where there is no border: two outlines in one place would
    // leave a trace between them.
    let from = |width: f64| if width > 0.0 { width } else { -1.0 };
    let Rect { x0, y0, x1, y1 } = shape.rect();
    let inner = Rect::new(
        x0 + from(left),
        y0 + from(top),
        x1 - from(right),
        y1 - from(bottom),
    );
    let mut ring = BezPath::new();
    ring.extend(shape.rect().inflate(2.0, 2.0).path_elements(0.1));
    if inner.width() > 0.0 && inner.height() > 0.0 {
        let radii = shape.radii();
        let less = |radius: f64, a: f64, b: f64| (radius - a.max(b)).max(0.0);
        let inside = RoundedRectRadii::new(
            less(radii.top_left, top, left),
            less(radii.top_right, top, right),
            less(radii.bottom_right, bottom, right),
            less(radii.bottom_left, bottom, left),
        );
        ring.extend(inner.to_rounded_rect(inside).path_elements(0.1));
    }
    canvas.push_clip_layer(Fill::NonZero, at, &shape);
    canvas.fill(Fill::EvenOdd, at, color(ink), None, &ring);
    canvas.pop_layer();
}

/// CSS's box shadow: a blurred box, painted outside the view only, so a
/// translucent one does not show its own.
fn paint_shadow(canvas: &mut Canvas, shown: &Shown, at: Affine, shape: RoundedRect) {
    let [x, y, blur, spread] = shown.shadow.map(f64::from);
    let shadow = shape.rect().inflate(spread, spread) + Vec2::new(x, y);
    let radii = grown(shape.radii(), spread);
    // Blurred, its corners are all alike.
    let RoundedRectRadii {
        top_left: a,
        top_right: b,
        bottom_right: c,
        bottom_left: d,
    } = radii;
    let radius = a.max(b).max(c).max(d);
    let ink = color(shown.shadow_color);
    let mut outside = BezPath::new();
    outside.extend(
        shadow
            .inflate(blur * 2.0, blur * 2.0)
            .union(shape.rect())
            .path_elements(0.1),
    );
    outside.extend(shape.path_elements(0.1));
    canvas.push_clip_layer(Fill::EvenOdd, at, &outside);
    if blur > 0.0 {
        // A CSS blur radius is twice the Gaussian's standard deviation.
        canvas.draw_blurred_rounded_rect(at, shadow, ink, radius, blur / 2.0);
    } else {
        canvas.fill(Fill::NonZero, at, ink, None, &shadow.to_rounded_rect(radii));
    }
    canvas.pop_layer();
}

/// Around what has the keyboard: blue, with white on both sides of it so that
/// it shows on any colour.
fn paint_ring(canvas: &mut Canvas, view: &View, parent: Affine) {
    let [_, _, w, h] = view.frame.map(f64::from);
    let at = place(view, &view.shown(), parent);
    let radii = radii_of(view);
    let whole = [Rect::new(0.0, 0.0, w, h)];
    let lines: Vec<Rect> = view
        .boxes
        .iter()
        .map(|b| b.map(f64::from))
        .map(|[x, y, w, h]| Rect::new(x, y, x + w, y + h))
        .collect();
    // An element in a text: around its words, on each line they are on.
    let boxes = if view.kind == Kind::Run {
        &lines[..]
    } else {
        &whole
    };
    for area in boxes {
        let around = |gap: f64| area.inflate(gap, gap).to_rounded_rect(grown(radii, gap));
        canvas.stroke(&Stroke::new(4.0), at, Color::WHITE, None, &around(2.0));
        canvas.stroke(&Stroke::new(2.0), at, RING, None, &around(2.0));
    }
}

/// `focus`: it has the keyboard, and whether its caret shows now.
fn paint_field(canvas: &mut Canvas, field: &mut Field, focus: Option<bool>, at: Affine) {
    let picture = field.picture();
    let [x, y, w, h] = picture.clip.map(f64::from);
    // The caret may stand on the box's very edge.
    let clip = Rect::new(x - 1.0, y, x + w + 1.0, y + h);
    canvas.push_clip_layer(Fill::NonZero, at, &clip);
    let inside = |(x, y): (f32, f32)| at * Affine::translate((f64::from(x), f64::from(y)));
    let text_at = inside(picture.origin);
    let rect = |b: BoundingBox| Rect::new(b.x0, b.y0, b.x1, b.y1);
    if let Some((hint, origin)) = picture.hint {
        paint_text(canvas, hint, inside(origin));
    }
    if focus.is_some() {
        for selected in picture.selection {
            canvas.fill(Fill::NonZero, text_at, SELECTION, None, &rect(selected));
        }
    }
    if let Some(text) = picture.text {
        paint_text(canvas, text, text_at);
        // The caret is of the text's colour, which an empty one has too.
        let ink = text.styles().first().map(|style| style.brush);
        if let (Some(true), Some(caret), Some(ink)) = (focus, picture.caret, ink) {
            let ink = color(u32::from_be_bytes(ink));
            canvas.fill(Fill::NonZero, text_at, ink, None, &rect(caret));
        }
    }
    let mut waves = BezPath::new();
    for [left, right, top] in picture.wrong {
        wave(&mut waves, left.into(), right.into(), top.into());
    }
    canvas.stroke(&Stroke::new(1.1), text_at, WRONG, None, &waves);
    canvas.pop_layer();
}

/// Up and down from `left` to `right`, 2 dp a side.
fn wave(path: &mut BezPath, left: f64, right: f64, top: f64) {
    let steps = ((right - left) / 2.0).round().max(2.0) as usize;
    let step = (right - left) / steps as f64;
    path.move_to((left, top + 1.0));
    for n in 0..steps {
        let x = left + step * n as f64;
        let peak = if n % 2 == 0 { top - 1.0 } else { top + 3.0 };
        path.quad_to((x + step / 2.0, peak), (x + step, top + 1.0));
    }
}

/// The colour behind an element of a text, on each line it is on.
fn paint_mark(canvas: &mut Canvas, run: &View, text: Affine) {
    if is_clear(run.look.background) {
        return;
    }
    let [left, top, ..] = run.frame;
    for [x, y, w, h] in &run.boxes {
        let [x, y, w, h] = [left + x, top + y, *w, *h].map(f64::from);
        let area = Rect::new(x, y, x + w, y + h).to_rounded_rect(f64::from(run.look.radius));
        let ink = color(run.look.background);
        canvas.fill(Fill::NonZero, text, ink, None, &area);
    }
}

fn paint_text(canvas: &mut Canvas, layout: &Layout<Ink>, at: Affine) {
    for line in layout.lines() {
        // The space a line wraps at hangs past its end: nothing is drawn there.
        let metrics = line.metrics();
        let end = metrics.offset + metrics.advance - metrics.hanging_advance;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyphs) = item else {
                continue;
            };
            let run = glyphs.run();
            let coords: Vec<i16> = run
                .normalized_coords()
                .iter()
                .map(|c| c.to_bits())
                .collect();
            let synthesis = run.synthesis();
            let ink = color(u32::from_be_bytes(glyphs.style().brush));
            let metrics = run.font_metrics();
            let mut rule = |offset: f32, size: f32| {
                let top = f64::from(glyphs.baseline() - offset);
                let left = f64::from(glyphs.offset());
                let right = f64::from((glyphs.offset() + glyphs.advance()).min(end));
                let line = Rect::new(left, top, right, top + f64::from(size));
                canvas.fill(Fill::NonZero, at, ink, None, &line);
            };
            // A link's, or what an IME is composing.
            if glyphs.style().underline.is_some() {
                rule(metrics.underline_offset, metrics.underline_size);
            }
            if glyphs.style().strikethrough.is_some() {
                rule(metrics.strikethrough_offset, metrics.strikethrough_size);
            }
            let slant = synthesis
                .skew()
                .map(|angle| Affine::skew(f64::from(angle.to_radians().tan()), 0.0));
            canvas
                .draw_glyphs(run.font())
                .font_size(run.font_size())
                .transform(at)
                .glyph_transform(slant)
                .normalized_coords(&coords)
                .brush(ink)
                .draw(
                    Fill::NonZero,
                    glyphs.positioned_glyphs().map(|g| Glyph {
                        id: g.id,
                        x: g.x,
                        y: g.y,
                    }),
                );
        }
    }
}

fn paint_drawing(canvas: &mut Canvas, view: &View, at: Affine) {
    let [min_x, min_y, box_w, box_h] = view.drawing.view_box.map(f64::from);
    if box_w <= 0.0 || box_h <= 0.0 {
        return;
    }
    let (w, h) = (f64::from(view.frame[2]), f64::from(view.frame[3]));
    let (sx, sy) = if view.drawing.stretch {
        (w / box_w, h / box_h)
    } else {
        let fit = (w / box_w).min(h / box_h);
        (fit, fit)
    };
    let at = at
        * Affine::translate(((w - box_w * sx) / 2.0, (h - box_h * sy) / 2.0))
        * Affine::scale_non_uniform(sx, sy)
        * Affine::translate((-min_x, -min_y));
    for shape in &view.drawing.shapes {
        if !is_clear(shape.fill) {
            canvas.fill(shape.rule, at, color(shape.fill), None, &shape.path);
        }
        if !is_clear(shape.stroke) && shape.stroke_width > 0.0 {
            let stroke = Stroke::new(f64::from(shape.stroke_width))
                .with_caps(shape.cap)
                .with_join(shape.join)
                .with_miter_limit(f64::from(shape.miter));
            canvas.stroke(&stroke, at, color(shape.stroke), None, &shape.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_host::Host;

    /// How much a text draws, in a box with these props.
    fn drawn(props: &str) -> usize {
        let (mut host, mut scene, mut out) = (Host::default(), Scene::default(), Vec::new());
        let ops = format!(
            r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{props}],["c",3,"RCTText",{{}}],
            ["c",4,"RCTRawText",{{"text":"Panel"}}],["k",3,[4]],["k",2,[3]],["k",1,[2]],["r",1]]"#
        );
        host.commit(ops.as_bytes(), &mut out).unwrap();
        scene.apply(&out).unwrap();
        let mut canvas = Canvas::new();
        paint(&mut scene, &mut canvas, Affine::IDENTITY, 400.0, 800.0);
        canvas.encoding().resources.glyphs.len()
    }

    #[test]
    fn a_text_in_a_hidden_box_is_not_drawn() {
        assert_eq!(drawn("{}"), 5);
        assert_eq!(drawn(r#"{"display":"none"}"#), 0);
    }

    #[test]
    fn a_text_for_screen_readers_is_not_drawn() {
        assert_eq!(drawn(r#"{"width":1,"height":1,"overflow":"hidden"}"#), 0);
        assert_eq!(drawn(r#"{"width":1,"height":1}"#), 5);
    }
}
