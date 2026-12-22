//! The mounted views, drawn into a vello scene.

use parley::PositionedLayoutItem;
use vello::kurbo::{Affine, BezPath, Rect, RoundedRect, Shape as _, Stroke, Vec2};
use vello::peniko::{BlendMode, Color, Fill};
use vello::{Glyph, Scene as Canvas};

use crate::scene::{Kind, Scene, View};

fn color(argb: u32) -> Color {
    let [a, r, g, b] = argb.to_be_bytes();
    Color::from_rgba8(r, g, b, a)
}

const fn is_clear(argb: u32) -> bool {
    argb >> 24 == 0
}

/// How dark a pressed view gets: the ripple's stand-in.
const PRESSED: Color = Color::from_rgba8(0, 0, 0, 24);
const THUMB: Color = Color::from_rgba8(120, 120, 120, 140);
const THUMB_WIDTH: f64 = 6.0;

/// Draw the tree at `scale` device px per dp, for a surface `width` × `height` px.
pub fn paint(scene: &mut Scene, canvas: &mut Canvas, scale: f64, width: f64, height: f64) {
    canvas.reset();
    if let Some(root) = scene.root {
        let window = Rect::new(0.0, 0.0, width, height);
        paint_view(scene, canvas, root, Affine::scale(scale), window);
    }
}

/// `visible` is what clips have left of the window, in device px.
fn paint_view(scene: &mut Scene, canvas: &mut Canvas, tag: i32, parent: Affine, visible: Rect) {
    // Taken out of the map while its children draw, and put back.
    let Some(mut view) = scene.views.remove(&tag) else {
        return;
    };
    paint_taken(scene, canvas, &mut view, parent, visible);
    scene.views.insert(tag, view);
}

fn paint_taken(
    scene: &mut Scene,
    canvas: &mut Canvas,
    view: &mut View,
    parent: Affine,
    visible: Rect,
) {
    let [x, y, w, h] = view.frame.map(f64::from);
    let animated = view.animated;
    let opacity = animated.opacity.unwrap_or(view.look.opacity);
    if !animated.visible || opacity <= 0.0 {
        return;
    }
    let (dx, dy) = animated.translate;
    let mut at = parent * Affine::translate((x + f64::from(dx), y + f64::from(dy)));
    if animated.scale != 1.0 {
        at *= Affine::scale_about(f64::from(animated.scale), (w / 2.0, h / 2.0));
    }
    let bounds = Rect::new(0.0, 0.0, w, h);
    let radius = f64::from(view.look.radius).min(w.min(h) / 2.0);
    let shape = bounds.to_rounded_rect(radius);
    let clips = view.effects.clip || view.kind == Kind::Scroll;
    let [shadow_x, shadow_y, blur, spread] = view.effects.shadow.map(f64::from);
    // Outside what shows, a leaf or a box that clips draws nothing; any other
    // box may hold a child that overflows it.
    let reach = blur + spread.abs() + shadow_x.abs().max(shadow_y.abs()) + 1.0;
    let on_screen = at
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
        if !is_clear(view.effects.shadow_color) {
            paint_shadow(canvas, view, at, shape);
        }
        if !is_clear(view.look.background) {
            canvas.fill(Fill::NonZero, at, color(view.look.background), None, &shape);
        }
        let border = f64::from(view.look.border_width);
        if border > 0.0 && !is_clear(view.look.border_color) {
            let inner = bounds.inset(-border / 2.0);
            canvas.stroke(
                &Stroke::new(border),
                at,
                color(view.look.border_color),
                None,
                &inner.to_rounded_rect((radius - border / 2.0).max(0.0)),
            );
        }
        match view.kind {
            Kind::Text => paint_text(canvas, view, at),
            Kind::Input => {
                let height = view.text().map_or(0.0, |t| f64::from(t.height()));
                let inset = Affine::translate((f64::from(view.inset), (h - height) / 2.0));
                paint_text(canvas, view, at * inset);
            }
            Kind::Vector => paint_drawing(canvas, view, at),
            Kind::View | Kind::Scroll | Kind::Image => {}
        }
    }
    if !view.children.is_empty() {
        let mut visible = visible;
        if clips {
            visible = visible.intersect(at.transform_rect_bbox(bounds));
            canvas.push_clip_layer(Fill::NonZero, at, &shape);
        }
        let inside = at * Affine::translate((0.0, -f64::from(view.scroll)));
        for child in &view.children {
            paint_view(scene, canvas, *child, inside, visible);
        }
        if view.kind == Kind::Scroll {
            // Its own frame is out of the map: the range is read from the children.
            let content = view
                .children
                .iter()
                .filter_map(|c| scene.views.get(c))
                .map(|c| f64::from(c.frame[1] + c.frame[3]))
                .fold(0.0, f64::max);
            paint_thumb(canvas, at, bounds, content, f64::from(view.scroll));
        }
        if clips {
            canvas.pop_layer();
        }
    }
    if view.pressed {
        canvas.fill(Fill::NonZero, at, PRESSED, None, &shape);
    }
    if layered {
        canvas.pop_layer();
    }
}

/// CSS's box shadow: a blurred box, painted outside the view only, so a
/// translucent one does not show its own.
fn paint_shadow(canvas: &mut Canvas, view: &View, at: Affine, shape: RoundedRect) {
    let [x, y, blur, spread] = view.effects.shadow.map(f64::from);
    let shadow = shape.rect().inflate(spread, spread) + Vec2::new(x, y);
    let radius = (shape.radii().top_left + spread).max(0.0);
    let ink = color(view.effects.shadow_color);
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
        canvas.fill(
            Fill::NonZero,
            at,
            ink,
            None,
            &shadow.to_rounded_rect(radius),
        );
    }
    canvas.pop_layer();
}

fn paint_text(canvas: &mut Canvas, view: &mut View, at: Affine) {
    let Some(layout) = view.text() else {
        return;
    };
    for line in layout.lines() {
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
            let slant = synthesis
                .skew()
                .map(|angle| Affine::skew(f64::from(angle.to_radians().tan()), 0.0));
            canvas
                .draw_glyphs(run.font())
                .font_size(run.font_size())
                .transform(at)
                .glyph_transform(slant)
                .normalized_coords(&coords)
                .brush(color(u32::from_be_bytes(glyphs.style().brush)))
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

/// Where a scroll view is in its content. Shown, not draggable yet.
fn paint_thumb(canvas: &mut Canvas, at: Affine, bounds: Rect, content: f64, offset: f64) {
    let height = bounds.height();
    if content <= height {
        return;
    }
    let length = (height * height / content).max(24.0).min(height);
    let top = (height - length) * (offset / (content - height));
    let right = bounds.width() - 2.0;
    let thumb = Rect::new(right - THUMB_WIDTH, top, right, top + length);
    canvas.fill(
        Fill::NonZero,
        at,
        THUMB,
        None,
        &thumb.to_rounded_rect(THUMB_WIDTH / 2.0),
    );
}
