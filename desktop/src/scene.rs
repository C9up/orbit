//! The mounted views: orbit-host's mount operations applied to a retained
//! tree, what `OrbitHost.kt` does with Android views. Drawing reads it,
//! hit-testing and scrolling act on it. Nothing here touches the GPU.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use parley::Layout;
use serde_json::Value;
use vello::kurbo::{Affine, BezPath, Cap, Join, Point, Rect};
use vello::peniko::Fill;
use winit::keyboard::NamedKey;

use crate::access::Says;
use crate::field::Field;
use crate::finish::{Finish, Playing, Shown, Slide, Timing};
use crate::gradient::Ramp;
use crate::images::{Images, Props};
use crate::selection::Picked;
use crate::text::{self, Ink};

/// Little-endian reads that end instead of panicking on a short buffer.
pub struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes }
    }
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.bytes.split_at_checked(len)?;
        self.bytes = tail;
        Some(head)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.take(4)?.try_into().ok().map(i32::from_le_bytes)
    }
    pub fn f32(&mut self) -> Option<f32> {
        self.take(4)?.try_into().ok().map(f32::from_le_bytes)
    }
    pub fn blob(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.i32()?).ok()?;
        self.take(len)
    }
    pub fn str(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.blob()?).ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    View,
    Text,
    Scroll,
    Input,
    Image,
    Vector,
    /// An element in a text: some of its words.
    Run,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub background: u32,
    pub border_color: u32,
    /// Top, right, bottom, left, as CSS orders them.
    pub border_widths: [f32; 4],
    pub radius: f32,
    pub opacity: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Effects {
    pub shadow: [f32; 4],
    pub shadow_color: u32,
    pub clip: bool,
}

pub struct Shape {
    pub fill: u32,
    pub rule: Fill,
    pub stroke: u32,
    pub stroke_width: f32,
    pub cap: Cap,
    pub join: Join,
    pub miter: f32,
    pub path: BezPath,
}

#[derive(Default)]
pub struct Drawing {
    pub view_box: [f32; 4],
    pub stretch: bool,
    pub shapes: Vec<Shape>,
}

/// What animations drive, over the look the commit set.
#[derive(Clone, Copy)]
pub struct Animated {
    pub opacity: Option<f32>,
    pub translate: (f32, f32),
    pub scale: f32,
    pub visible: bool,
}

impl Default for Animated {
    fn default() -> Self {
        Animated {
            opacity: None,
            translate: (0.0, 0.0),
            scale: 1.0,
            visible: true,
        }
    }
}

pub struct View {
    pub kind: Kind,
    /// x, y, width, height in the parent.
    pub frame: [f32; 4],
    pub look: Look,
    pub effects: Effects,
    pub children: Vec<i32>,
    pub animated: Animated,
    pub drawing: Drawing,
    pub pressed: bool,
    /// A `Kind::Input`'s text.
    pub field: Option<Box<Field>>,
    /// A `Kind::Image`'s source, and how it is shown.
    pub image: Option<Box<Props>>,
    /// What it is, for the keyboard and for a screen reader.
    pub says: Option<Box<Says>>,
    /// Painted over its background colour.
    pub gradient: Option<Box<Ramp>>,
    /// Its corners, and what of it moves.
    pub playing: Option<Box<Playing>>,
    /// A scroll view's offset, and where a wheel notch is taking it.
    pub scroll: f32,
    pub scroll_target: f32,
    /// Asked to go to its end: for how many more seconds it follows it, once
    /// there. A list learns its height as its rows are laid out.
    to_end: f32,
    /// Its last scroll is the user's doing, not the app's.
    by_user: bool,
    encoded: Vec<u8>,
    /// A `Kind::Run`: its bytes in the text, and a box for each line it is on,
    /// from its own corner.
    range: Range<usize>,
    pub boxes: Vec<[f32; 4]>,
    /// Laid out when first drawn: a text never shown costs its measure alone.
    laid: Option<Layout<Ink>>,
    /// How far a text's box holds its words from its left, top, right and
    /// bottom edges: its border and padding.
    pub inset: [f32; 4],
}

impl View {
    /// How it shows now.
    pub fn shown(&self) -> Shown {
        self.playing.as_ref().map_or_else(
            || Shown::plain(self.look, self.effects),
            |playing| playing.shown(),
        )
    }

    fn new(kind: Kind) -> View {
        View {
            kind,
            frame: [0.0; 4],
            look: Look {
                opacity: 1.0,
                ..Look::default()
            },
            effects: Effects::default(),
            children: Vec::new(),
            animated: Animated::default(),
            drawing: Drawing::default(),
            pressed: false,
            field: (kind == Kind::Input).then(Box::default),
            image: None,
            says: None,
            gradient: None,
            playing: None,
            scroll: 0.0,
            scroll_target: 0.0,
            to_end: 0.0,
            by_user: false,
            encoded: Vec::new(),
            range: 0..0,
            boxes: Vec::new(),
            laid: None,
            inset: [0.0; 4],
        }
    }

    pub fn text(&mut self) -> Option<&Layout<Ink>> {
        if self.laid.is_none() && !self.encoded.is_empty() {
            let [left, _, right, _] = self.inset;
            self.laid = text::layout(&self.encoded, (self.frame[2] - left - right).max(0.0));
        }
        self.laid.as_ref()
    }

    /// The colour a text starts with, ARGB.
    pub fn ink(&mut self) -> Option<u32> {
        let style = self.text()?.styles().first()?;
        Some(u32::from_be_bytes(style.brush))
    }

    /// A text's content.
    pub fn plain(&self) -> String {
        text::plain(&self.encoded)
    }

    /// From its own space to its parent's.
    pub fn place(&self, parent: Affine) -> Affine {
        crate::paint::place(self, &self.shown(), parent)
    }

    /// Whether a point of its frame is on it.
    fn covers(&self, x: f32, y: f32) -> bool {
        let within = |[left, top, w, h]: [f32; 4]| {
            (left..left + w).contains(&x) && (top..top + h).contains(&y)
        };
        match self.kind {
            Kind::Run => self.boxes.iter().any(|lines| within(*lines)),
            _ => within([0.0, 0.0, self.frame[2], self.frame[3]]),
        }
    }

    /// A text's payload: its inset, then its runs.
    fn set_text(&mut self, payload: &[u8]) -> Option<()> {
        let mut r = Reader::new(payload);
        self.inset = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        self.encoded = payload.get(16..)?.to_vec();
        self.laid = None;
        Some(())
    }
}

/// What the scene holds for one window, while it looks at another.
#[derive(Default)]
pub struct Sight {
    window: i32,
    root: Option<i32>,
    focus: Option<i32>,
    entered: Vec<(i32, i32)>,
    closed: bool,
    back: Option<i32>,
    ring: bool,
    caret: bool,
    picked: Option<Picked>,
}

impl Sight {
    pub fn of(window: i32) -> Sight {
        Sight {
            window,
            ..Sight::default()
        }
    }
}

/// The views of every window. What is asked of it, and what it is told, is
/// about the one it looks at (`swap`).
#[derive(Default)]
pub struct Scene {
    pub views: HashMap<i32, View>,
    /// The window looked at: 0 for the app's own.
    window: i32,
    /// Its root.
    pub root: Option<i32>,
    /// The app's own window's root, and those of the others.
    main: Option<i32>,
    windows: HashMap<i32, i32>,
    /// The `z-index` of those that have one.
    raised: HashMap<i32, i64>,
    /// The field, or what can be pressed, that has the keyboard.
    pub focus: Option<i32>,
    /// The control each toolbar was left on.
    left_on: HashMap<i32, i32>,
    /// What had it when it went into each layer that had it.
    entered: Vec<(i32, i32)>,
    /// A layer closed, whose exit may still play.
    closed: bool,
    /// The layer that had it closed: what gets it back.
    pub back: Option<i32>,
    /// It got it from the keyboard: a ring shows where it is.
    pub ring: bool,
    /// Whether its caret shows now, as it blinks.
    pub caret: bool,
    /// The texts selected outside the fields.
    pub picked: Option<Picked>,
    pub images: Images,
    /// The scroll view whose thumb the mouse is on, or holds.
    pub grip: Option<i32>,
    /// Motion values that reached a view before its creation.
    early: HashMap<i32, Vec<(u8, f32)>>,
    /// What the ops being applied say of a view's finish, or of what it plays.
    finished: HashMap<i32, Option<Finish>>,
    /// The views that have a finish, and the frames painted.
    players: HashMap<i32, Finish>,
    /// What a section that opens or closes moves.
    slide: Option<Slide>,
    /// The frames the ops being applied changed, as they showed.
    framed: HashMap<i32, [f32; 4]>,
    /// The texts whose elements are to be placed again.
    moved: Vec<i32>,
    pub frame: u64,
    scrolls: Vec<i32>,
}

/// A malformed batch: orbit-host and this file disagree on the encoding.
#[derive(Debug, PartialEq)]
pub struct BadOps;

/// The offset left to cover below which a smooth scroll is over, in dp.
const SCROLL_DONE: f32 = 0.4;
/// The time constant of a wheel notch's glide, in seconds.
const SCROLL_GLIDE: f32 = 0.055;
/// A scroll view's thumb: how thick, how thick under the mouse, how far from
/// the edge, and the shortest it gets, in dp.
const THUMB: f64 = 6.0;
const THUMB_HELD: f64 = 10.0;
const THUMB_APART: f64 = 2.0;
const THUMB_LEAST: f64 = 24.0;
/// How long the end is followed once reached, in seconds.
const END_FOLLOWED: f32 = 0.3;

impl Scene {
    /// Look at another window: `sight` is what was kept of it, and gets what
    /// is to be kept of this one.
    pub fn swap(&mut self, sight: &mut Sight) {
        std::mem::swap(&mut self.window, &mut sight.window);
        std::mem::swap(&mut self.root, &mut sight.root);
        std::mem::swap(&mut self.focus, &mut sight.focus);
        std::mem::swap(&mut self.entered, &mut sight.entered);
        std::mem::swap(&mut self.closed, &mut sight.closed);
        std::mem::swap(&mut self.back, &mut sight.back);
        std::mem::swap(&mut self.ring, &mut sight.ring);
        std::mem::swap(&mut self.caret, &mut sight.caret);
        std::mem::swap(&mut self.picked, &mut sight.picked);
        self.find_root();
    }

    fn find_root(&mut self) {
        self.root = match self.window {
            0 => self.main,
            window => self.windows.get(&window).copied(),
        };
        self.images.window = self.window;
    }

    /// `apply`, when other windows are open: what was kept of them.
    pub fn apply_for(&mut self, ops: &[u8], others: &mut [&mut Sight]) -> Result<(), BadOps> {
        let mut had = Vec::new();
        for other in others.iter_mut() {
            self.swap(other);
            had.push(self.focus.is_some());
            self.look_at_picked();
            self.swap(other);
        }
        self.apply(ops)?;
        for (other, had) in others.iter_mut().zip(had) {
            self.swap(other);
            self.focus = self.focus.filter(|focus| self.views.contains_key(focus));
            self.closed = true;
            self.give_back(had);
            self.follow_picked();
            self.swap(other);
        }
        Ok(())
    }

    /// The other windows' roots are the app's root's children: they are not
    /// in its window.
    fn part_windows(&mut self) {
        if self.windows.is_empty() {
            return;
        }
        let roots: Vec<i32> = self.windows.values().copied().collect();
        if let Some(view) = self.main.and_then(|main| self.views.get_mut(&main)) {
            view.children.retain(|child| !roots.contains(child));
        }
        self.find_root();
    }

    pub fn apply(&mut self, ops: &[u8]) -> Result<(), BadOps> {
        let mut r = Reader::new(ops);
        let had = self.focus.is_some();
        self.look_at_picked();
        while !r.is_empty() {
            self.apply_one(&mut r).ok_or(BadOps)?;
        }
        self.part_windows();
        self.finish();
        self.place_runs();
        self.give_back(had);
        self.clamp_scrolls();
        self.follow_picked();
        Ok(())
    }

    fn apply_one(&mut self, r: &mut Reader) -> Option<()> {
        let code = r.u8()?;
        let tag = r.i32()?;
        if matches!(code, 4 | 5 | 10) && self.players.contains_key(&tag) {
            self.finished.entry(tag).or_default();
        }
        match code {
            1 => {
                let kind = match r.u8()? {
                    0 => Kind::View,
                    1 => Kind::Text,
                    2 => Kind::Scroll,
                    3 => Kind::Input,
                    4 => Kind::Image,
                    5 => Kind::Vector,
                    _ => return None,
                };
                self.forget(tag);
                self.views.insert(tag, View::new(kind));
                self.scrolls.retain(|t| *t != tag);
                if kind == Kind::Scroll {
                    self.scrolls.push(tag);
                }
                for (prop, value) in self.early.remove(&tag).unwrap_or_default() {
                    self.animate(tag, prop, value);
                }
            }
            2 => {
                self.forget(tag);
                self.left_on.remove(&tag);
                self.raised.remove(&tag);
                if let Some(view) = self.views.remove(&tag) {
                    if view.image.is_some() {
                        self.images.release(tag);
                    }
                    if view.kind == Kind::Text {
                        self.drop_runs(&view.children, &[]);
                    }
                }
                self.windows.retain(|_, root| *root != tag);
                self.scrolls.retain(|t| *t != tag);
                self.early.remove(&tag);
                self.players.remove(&tag);
                self.finished.remove(&tag);
            }
            3 => {
                let children = (0..r.i32()?).map(|_| r.i32()).collect::<Option<_>>()?;
                self.views.get_mut(&tag)?.children = children;
            }
            4 => {
                let frame = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                let view = self.views.get_mut(&tag)?;
                if frame[2] != view.frame[2] {
                    view.laid = None;
                }
                self.framed.entry(tag).or_insert(view.frame);
                view.frame = frame;
                self.moved.push(tag);
            }
            5 => {
                let look = Look {
                    background: r.i32()? as u32,
                    border_color: r.i32()? as u32,
                    border_widths: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
                    radius: r.f32()?,
                    opacity: r.f32()?,
                };
                self.views.get_mut(&tag)?.look = look;
            }
            6 => {
                let payload = r.blob()?;
                self.views.get_mut(&tag)?.set_text(payload)?;
                self.moved.push(tag);
            }
            7 => {
                self.main = Some(tag);
                self.find_root();
            }
            8 => {
                let field = serde_json::from_slice(r.blob()?).ok()?;
                self.views.get_mut(&tag)?.field.as_mut()?.apply(&field);
            }
            9 => {
                let image = serde_json::from_slice(r.blob()?).ok()?;
                self.views.get_mut(&tag)?.image = Some(Box::new(Props::read(&image)));
            }
            10 => {
                let shadow = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                let shadow_color = r.i32()? as u32;
                // The backdrop blur: not drawn yet.
                r.f32()?;
                let clip = r.u8()? != 0;
                self.views.get_mut(&tag)?.effects = Effects {
                    shadow,
                    shadow_color,
                    clip,
                };
            }
            11 => {
                let drawing = read_drawing(r.blob()?)?;
                self.views.get_mut(&tag)?.drawing = drawing;
            }
            16 => {
                let said: Value = serde_json::from_slice(r.blob()?).ok()?;
                match said["z"].as_i64() {
                    Some(z) if z != 0 => self.raised.insert(tag, z),
                    _ => self.raised.remove(&tag),
                };
            }
            14 => {
                let finish = serde_json::from_slice(r.blob()?).ok()?;
                self.finished.insert(tag, Some(Finish::read(&finish)));
            }
            12 => {
                // A gradient: its angle, its corner, its colours and where they are.
                let angle = r.f32()?;
                let corner = (r.u8()? as i8, r.u8()? as i8);
                let count = usize::try_from(r.i32()?).ok()?;
                let mut stops = Vec::with_capacity(count.min(32));
                for _ in 0..count {
                    stops.push((r.i32()? as u32, r.f32()?));
                }
                self.views.get_mut(&tag)?.gradient = Ramp::new(angle, corner, stops).map(Box::new);
            }
            13 => {
                let said = serde_json::from_slice(r.blob()?).ok()?;
                let says = Says::read(&said);
                self.closed |= says.layer && says.hidden;
                if let Some(window) = says.window {
                    self.windows.insert(window, tag);
                }
                self.views.get_mut(&tag)?.says = Some(Box::new(says));
            }
            15 => {
                let said: Vec<(i32, usize, usize, Value)> =
                    serde_json::from_slice(r.blob()?).ok()?;
                let runs: Vec<i32> = said.iter().map(|(run, ..)| *run).collect();
                let before = std::mem::take(&mut self.views.get_mut(&tag)?.children);
                self.drop_runs(&before, &runs);
                for (run, start, end, says) in said {
                    let view = self
                        .views
                        .entry(run)
                        .or_insert_with(|| View::new(Kind::Run));
                    view.range = start..end;
                    view.look.background = says["fill"].as_i64().unwrap_or(0) as u32;
                    view.look.radius = says["round"].as_f64().unwrap_or(0.0) as f32;
                    view.says = Some(Box::new(Says::read(&says)));
                }
                self.views.get_mut(&tag)?.children = runs;
                self.moved.push(tag);
            }
            _ => return None,
        }
        Some(())
    }

    fn drop_runs(&mut self, runs: &[i32], kept: &[i32]) {
        for run in runs.iter().filter(|run| !kept.contains(run)) {
            self.forget(*run);
            self.views.remove(run);
        }
    }

    /// Where the elements of the texts that changed are, now they are laid out.
    fn place_runs(&mut self) {
        for tag in std::mem::take(&mut self.moved) {
            let Some(view) = self.views.get_mut(&tag) else {
                continue;
            };
            if view.kind != Kind::Text || view.children.is_empty() {
                continue;
            }
            let (runs, whole) = (view.children.clone(), view.plain());
            let range_of = |run: &i32| self.views.get(run).map_or(0..0, |view| view.range.clone());
            let ranges: Vec<_> = runs.iter().map(range_of).collect();
            let Some(view) = self.views.get_mut(&tag) else {
                continue;
            };
            let [left, top, ..] = view.inset;
            let Some(layout) = view.text() else { continue };
            let placed: Vec<Vec<[f32; 4]>> = ranges
                .into_iter()
                .map(|range| {
                    let boxes = text::boxes(layout, range);
                    boxes
                        .into_iter()
                        .map(|[x, y, w, h]| [x + left, y + top, w, h])
                        .collect()
                })
                .collect();
            for (run, boxes) in runs.iter().zip(placed) {
                let Some(view) = self.views.get_mut(run) else {
                    continue;
                };
                let least = |at: usize| boxes.iter().map(|b| b[at]).fold(f32::MAX, f32::min);
                let most = |at: usize| boxes.iter().map(|b| b[at] + b[at + 2]).fold(0.0, f32::max);
                view.frame = if boxes.is_empty() {
                    [0.0; 4]
                } else {
                    let (left, top) = (least(0), least(1));
                    [left, top, most(0) - left, most(1) - top]
                };
                let [left, top, ..] = view.frame;
                view.boxes = boxes
                    .iter()
                    .map(|[x, y, w, h]| [x - left, y - top, *w, *h])
                    .collect();
                let words = whole.get(view.range.clone()).unwrap_or("");
                view.encoded = text::encode(words, 0, 0.0, 400, 0);
            }
        }
    }

    /// The ops are all read: what they changed starts to play.
    fn finish(&mut self) {
        let mut sections = Vec::new();
        for (tag, finish) in std::mem::take(&mut self.finished) {
            let Some(finish) = finish.or_else(|| self.players.get(&tag).copied()) else {
                continue;
            };
            let Some(view) = self.views.get_mut(&tag) else {
                continue;
            };
            let before = self.players.insert(tag, finish);
            let section = finish.section();
            if section != before.and_then(|finish| finish.section()) {
                sections.extend(section.map(|(timing, opens)| (tag, timing, opens)));
            }
            let plain = Shown::plain(view.look, view.effects);
            let size = [view.frame[2], view.frame[3]];
            match &mut view.playing {
                Some(playing) => playing.change(finish, plain, size),
                None => view.playing = Some(Box::new(Playing::new(finish, plain, size))),
            }
        }
        self.start_slide(&sections);
    }

    /// `sections` start to open or close in this commit.
    fn start_slide(&mut self, sections: &[(i32, Timing, bool)]) {
        let framed = std::mem::take(&mut self.framed);
        if let Some((_, timing, _)) = sections.first() {
            let under_way = self.slide.take();
            self.slide = Some(Slide::new(*timing, under_way, &self.views));
        }
        let Some(slide) = &mut self.slide else { return };
        for (tag, now) in framed {
            let Some(view) = self.views.get_mut(&tag) else {
                continue;
            };
            // What had no place yet, or none while hidden, is there at once.
            let mut from = now;
            if now[2] <= 0.0 && now[3] <= 0.0 {
                let opens = |section: &(i32, Timing, bool)| section.0 == tag && section.2;
                if !sections.iter().any(opens) {
                    continue;
                }
                from = [view.frame[0], view.frame[1], view.frame[2], 0.0];
            }
            if slide.take(tag, from, view.frame) {
                view.frame = [from[0], from[1], view.frame[2], from[3]];
            }
        }
    }

    /// Transitions and animations, `now` seconds from the app's start. Whether
    /// a slide just ended: the views are where the commits put them.
    pub fn play(&mut self, now: f64) -> bool {
        let slid = self.slide.is_some();
        if let Some(mut slide) = self.slide.take() {
            if slide.tick(now, &mut self.views) {
                self.slide = Some(slide);
            }
            self.clamp_scrolls();
        }
        for tag in self.players.keys() {
            if let Some(View {
                playing: Some(playing),
                ..
            }) = self.views.get_mut(tag)
            {
                playing.tick(now);
            }
        }
        slid && self.slide.is_none()
    }

    /// Whether they need another frame than the one just painted.
    pub fn plays(&self) -> bool {
        self.slide.is_some()
            || self.players.keys().any(|tag| {
                let playing = self.views.get(tag).and_then(|view| view.playing.as_ref());
                playing.is_some_and(|playing| playing.moves(self.frame))
            })
    }

    fn forget(&mut self, tag: i32) {
        self.focus = self.focus.filter(|focus| *focus != tag);
    }

    /// The layer above the app a view is in.
    fn layer_of(&self, tag: i32) -> Option<i32> {
        let at = *self.path_to(tag)?.get(1)?;
        let says = self.views.get(&at)?.says.as_ref()?;
        says.layer.then_some(at)
    }

    /// The keyboard goes to `tag`: what a layer gives it back to.
    pub fn entering(&mut self, tag: i32) {
        let Some(layer) = self.layer_of(tag) else {
            return;
        };
        let Some(from) = self.focus.filter(|on| self.layer_of(*on) != Some(layer)) else {
            return;
        };
        self.entered.retain(|(at, _)| *at != layer);
        self.entered.push((layer, from));
    }

    /// Layers may have closed: the keyboard one of them had goes back to what
    /// had it before, itself in a layer still open.
    fn give_back(&mut self, had: bool) {
        let hidden = |scene: &Scene, layer: i32| {
            let says = scene.views.get(&layer).and_then(|view| view.says.as_ref());
            says.is_none_or(|says| says.hidden)
        };
        if std::mem::take(&mut self.closed) {
            let on = self.focus.and_then(|focus| self.layer_of(focus));
            if on.is_some_and(|layer| hidden(self, layer)) {
                self.focus = None;
            }
        }
        let (open, closed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entered)
            .into_iter()
            .partition(|(layer, _)| !hidden(self, *layer));
        self.entered = open;
        if had && self.focus.is_none() {
            let mut before = closed.iter().rev().map(|(_, from)| *from);
            self.back = before.find(|from| self.focusable(*from));
        }
    }

    pub fn field(&mut self, tag: i32) -> Option<&mut Field> {
        self.views.get_mut(&tag)?.field.as_deref_mut()
    }

    /// The path from the root down to `tag`.
    pub fn path_to(&self, tag: i32) -> Option<Vec<i32>> {
        fn walk(scene: &Scene, at: i32, tag: i32, path: &mut Vec<i32>) -> bool {
            path.push(at);
            let found = at == tag
                || scene.views.get(&at).is_some_and(|view| {
                    view.children
                        .iter()
                        .any(|child| walk(scene, *child, tag, path))
                });
            if !found {
                path.pop();
            }
            found
        }
        let mut path = Vec::new();
        walk(self, self.root?, tag, &mut path).then_some(path)
    }

    /// From a view's own space to the window's, what scales it counted.
    pub fn place_of(&self, tag: i32) -> Option<Affine> {
        let mut place = Affine::IDENTITY;
        for at in self.path_to(tag)? {
            let view = self.views.get(&at)?;
            place = view.place(place);
            if at != tag {
                place *= Affine::translate((0.0, -f64::from(view.scroll)));
            }
        }
        Some(place)
    }

    /// Where a view's corner is in the window.
    #[cfg(test)]
    pub fn origin_of(&self, tag: i32) -> Option<(f32, f32)> {
        let Point { x, y } = self.place_of(tag)? * Point::ORIGIN;
        Some((x as f32, y as f32))
    }

    /// A point of the window in a view's own space.
    pub fn within(&self, tag: i32, x: f32, y: f32) -> Option<(f32, f32)> {
        across(self.place_of(tag)?, x, y)
    }

    /// Whether the keyboard can go to this view, wherever it is.
    pub fn focusable(&self, tag: i32) -> bool {
        let Some(view) = self.views.get(&tag) else {
            return false;
        };
        let says = view.says.as_deref();
        if says.is_some_and(|says| says.disabled) {
            return false;
        }
        match &view.field {
            Some(field) => field.editable,
            None => says.is_some_and(|says| says.press || says.tabindex.is_some()),
        }
    }

    /// Calls `each` on the shown views from `at` down, in the tree's order.
    fn shown(&self, at: i32, each: &mut impl FnMut(i32, &View)) {
        let Some(view) = self.views.get(&at) else {
            return;
        };
        if !view.animated.visible || view.says.as_ref().is_some_and(|says| says.hidden) {
            return;
        }
        each(at, view);
        for child in &view.children {
            self.shown(*child, each);
        }
    }

    /// What Tab goes through, in the tree's order: all the window holds, or
    /// what the last modal opened does.
    pub fn focusables(&self) -> Vec<i32> {
        let skipped = |tag: &i32| {
            let says = self.views.get(tag).and_then(|view| view.says.as_ref());
            says.is_some_and(|says| says.tabindex.is_some_and(|index| index < 0))
        };
        let mut all = self.reachable();
        all.retain(|tag| !skipped(tag));
        // Of a toolbar's, the one that has the keyboard, else the one it was
        // left on, else its first.
        let bars = self.in_toolbars();
        let mut stops: HashMap<i32, (u8, i32)> = HashMap::new();
        for tag in &all {
            let Some(bar) = bars.get(tag) else { continue };
            let claim = if self.focus == Some(*tag) {
                2
            } else {
                u8::from(self.left_on.get(bar) == Some(tag))
            };
            let stop = stops.entry(*bar).or_insert((claim, *tag));
            if claim > stop.0 {
                *stop = (claim, *tag);
            }
        }
        all.retain(|tag| {
            let stop = bars.get(tag).and_then(|bar| stops.get(bar));
            stop.is_none_or(|(_, stop)| stop == tag)
        });
        all
    }

    /// The toolbar each view in one is in.
    fn in_toolbars(&self) -> HashMap<i32, i32> {
        let mut out = HashMap::new();
        let mut left: Vec<(i32, Option<i32>)> =
            self.root.map(|root| (root, None)).into_iter().collect();
        while let Some((tag, bar)) = left.pop() {
            let Some(view) = self.views.get(&tag) else {
                continue;
            };
            if let Some(bar) = bar {
                out.insert(tag, bar);
            }
            let own = view.says.as_ref().is_some_and(|says| says.toolbar());
            let bar = if own { Some(tag) } else { bar };
            left.extend(view.children.iter().map(|child| (*child, bar)));
        }
        out
    }

    /// Where an arrow, Home or End goes from the focus in its toolbar, around
    /// its ends. `None` for any other key, or out of a toolbar.
    pub fn along_toolbar(&mut self, key: NamedKey) -> Option<i32> {
        let focus = self.focus?;
        let bars = self.in_toolbars();
        let bar = *bars.get(&focus)?;
        let vertical = self.views.get(&bar)?.says.as_ref()?.vertical;
        let mut inside = self.reachable();
        inside.retain(|tag| bars.get(tag) == Some(&bar));
        let at = inside.iter().position(|tag| *tag == focus)?;
        let last = inside.len() - 1;
        let to = match (key, vertical) {
            (NamedKey::ArrowLeft, false) | (NamedKey::ArrowUp, true) => {
                at.checked_sub(1).unwrap_or(last)
            }
            (NamedKey::ArrowRight, false) | (NamedKey::ArrowDown, true) => (at + 1) % (last + 1),
            (NamedKey::Home, _) => 0,
            (NamedKey::End, _) => last,
            _ => return None,
        };
        self.left_on.insert(bar, inside[to]);
        Some(inside[to])
    }

    /// What Tab goes to from the focus, which it may itself skip.
    pub fn after_focus(&self, back: bool) -> Option<i32> {
        let stops = self.focusables();
        let all = self.reachable();
        let at = self.focus.and_then(|on| all.iter().position(|t| *t == on));
        let is_stop = |tag: &&i32| stops.contains(tag);
        let next = match (at, back) {
            (Some(at), false) => all[at + 1..].iter().find(is_stop),
            (Some(at), true) => all[..at].iter().rev().find(is_stop),
            (None, _) => None,
        };
        next.or(if back { stops.last() } else { stops.first() })
            .copied()
    }

    /// The last modal opened, or the root.
    pub fn front(&self) -> Option<i32> {
        let mut front = self.root?;
        self.shown(front, &mut |tag, view| {
            if view.says.as_ref().is_some_and(|says| says.modal) {
                front = tag;
            }
        });
        Some(front)
    }

    /// Whether the app has a menu of its own at (x, y).
    pub fn menu_at(&self, x: f32, y: f32) -> bool {
        self.path_at(x, y).iter().any(|tag| {
            let says = self.views.get(tag).and_then(|view| view.says.as_ref());
            says.is_some_and(|says| says.menu)
        })
    }

    /// What the keyboard can be given to now, `tabindex="-1"` included.
    pub fn reachable(&self) -> Vec<i32> {
        let Some(from) = self.front() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.shown(from, &mut |tag, view| {
            // `hidden` lays a view out in no space.
            let laid_out = view.frame[2] > 0.0 && view.frame[3] > 0.0;
            if laid_out && self.focusable(tag) {
                out.push(tag);
            }
        });
        out
    }

    /// The app's own root, in the one orbit makes: it hears the keys typed
    /// while nothing has the keyboard.
    pub fn page(&self) -> Option<i32> {
        let root = self.root?;
        let layer = |tag: &&i32| {
            let says = self.views.get(tag).and_then(|view| view.says.as_ref());
            says.is_some_and(|says| says.layer)
        };
        let children = &self.views.get(&root)?.children;
        let mut pages = children.iter().filter(|tag| !layer(tag));
        match (pages.next(), pages.next()) {
            (Some(page), None) => Some(*page),
            _ => Some(root),
        }
    }

    /// Whether a key typed in `focus`, or anywhere when it is None, is heard.
    pub fn hears_keys(&self, focus: Option<i32>) -> bool {
        let Some(path) = focus.or_else(|| self.page()).and_then(|t| self.path_to(t)) else {
            return false;
        };
        path.iter().any(|tag| {
            let says = self.views.get(tag).and_then(|view| view.says.as_ref());
            says.is_some_and(|says| says.keys)
        })
    }

    /// The view shown with this `id`, if the keyboard can go to it.
    pub fn focusable_named(&self, id: &str, inside: bool) -> Option<i32> {
        let named = |view: &View| view.says.as_ref().is_some_and(|says| says.id == id);
        let (mut found, mut around) = (None, None);
        self.shown(self.root?, &mut |tag, view| {
            if named(view) {
                around = around.or(Some(tag));
                found = found.or(Some(tag).filter(|tag| self.focusable(*tag)));
            }
        });
        let mut first = None;
        if let Some(around) = around.filter(|_| inside) {
            self.shown(around, &mut |tag, view| {
                let index = view.says.as_ref().and_then(|says| says.tabindex);
                let stop = tag != around && index.is_none_or(|index| index >= 0);
                if first.is_none() && stop && self.focusable(tag) {
                    first = Some(tag);
                }
            });
        }
        first.or(found)
    }

    /// Whether the keyboard can go to something in this view.
    pub fn holds_focusable(&self, tag: i32) -> bool {
        let mut holds = false;
        self.shown(tag, &mut |at, _| holds |= at != tag && self.focusable(at));
        holds
    }

    /// What a click at (x, y) gives the keyboard to.
    pub fn focusable_at(&self, x: f32, y: f32) -> Option<i32> {
        let path = self.path_at(x, y);
        path.into_iter().rev().find(|tag| self.focusable(*tag))
    }

    /// Whether something disabled is under (x, y): it takes no press.
    pub fn disabled_at(&self, x: f32, y: f32) -> bool {
        self.path_at(x, y).iter().any(|tag| {
            let says = self.views.get(tag).and_then(|view| view.says.as_ref());
            says.is_some_and(|says| says.disabled)
        })
    }

    /// Whether the mouse moves the window from there: `data-window-drag`, but
    /// for what in it can be pressed.
    pub fn drags_at(&self, x: f32, y: f32) -> bool {
        for tag in self.path_at(x, y).iter().rev() {
            let Some(view) = self.views.get(tag) else {
                continue;
            };
            let Some(says) = &view.says else {
                continue;
            };
            if says.drag {
                return true;
            }
            if view.field.is_some() || says.press || says.keys || says.menu || says.control() {
                return false;
            }
        }
        false
    }

    /// The scroll view the keyboard moves: the one around the focus, or the
    /// largest shown.
    pub fn scroll_view(&self) -> Option<i32> {
        let scrolls = |tag: &i32| {
            let kind = self.views.get(tag).map(|view| view.kind);
            kind == Some(Kind::Scroll) && self.scroll_range(*tag) > 0.0
        };
        let around = self.focus.and_then(|focus| self.path_to(focus));
        if let Some(tag) = around.and_then(|path| path.into_iter().rev().find(scrolls)) {
            return Some(tag);
        }
        let mut largest = (0.0, None);
        self.shown(self.root?, &mut |tag, view| {
            let area = view.frame[2] * view.frame[3];
            if area > largest.0 && scrolls(&tag) {
                largest = (area, Some(tag));
            }
        });
        largest.1
    }

    /// Glide by `pages` of its height and `by` dp.
    pub fn glide_by(&mut self, tag: i32, pages: f32, by: f32) {
        let range = self.scroll_range(tag);
        if let Some(view) = self.views.get_mut(&tag) {
            view.to_end = if by == f32::MAX { END_FOLLOWED } else { 0.0 };
            view.by_user = true;
            let by = by + pages * view.frame[3];
            view.scroll_target = (view.scroll_target + by).clamp(0.0, range);
        }
    }

    /// Scroll what `tag` is in so that it shows.
    pub fn reveal(&mut self, tag: i32) {
        let Some(path) = self.path_to(tag) else {
            return;
        };
        let height = self.views.get(&tag).map_or(0.0, |view| view.frame[3]);
        // Its top, in the view the walk is at.
        let mut top = 0.0;
        for at in path.into_iter().rev() {
            let range = self.scroll_range(at);
            let Some(view) = self.views.get_mut(&at) else {
                return;
            };
            if view.kind == Kind::Scroll {
                let lowest = top + height - view.frame[3];
                let scroll = view.scroll_target.max(lowest).min(top).clamp(0.0, range);
                view.scroll = scroll;
                view.scroll_target = scroll;
                top -= scroll;
            }
            top += view.frame[1];
        }
    }

    /// A bound motion value (`orbit_host::motion`'s records).
    pub fn animate(&mut self, tag: i32, prop: u8, value: f32) {
        let Some(view) = self.views.get_mut(&tag) else {
            // The host sends a value once: kept for the view's creation.
            self.early.entry(tag).or_default().push((prop, value));
            return;
        };
        let animated = &mut view.animated;
        match prop {
            0 => animated.opacity = Some(value),
            1 => animated.translate.0 = value,
            2 => animated.translate.1 = value,
            3 => animated.scale = value,
            4 => animated.visible = value > 0.5,
            _ => {}
        }
    }

    /// How far a scroll view goes.
    pub fn scroll_range(&self, tag: i32) -> f32 {
        self.views.get(&tag).map_or(0.0, |view| self.range_of(view))
    }

    fn range_of(&self, view: &View) -> f32 {
        let content = view
            .children
            .iter()
            .filter_map(|c| self.views.get(c))
            .map(|c| c.frame[1] + c.frame[3])
            .fold(0.0, f32::max);
        (content - view.frame[3]).max(0.0)
    }

    /// Where the thumb of a scroll view is, over its content and in its own
    /// coordinates. None when all of it shows.
    pub fn thumb_of(&self, tag: i32, view: &View) -> Option<Rect> {
        let range = f64::from(self.range_of(view));
        if view.kind != Kind::Scroll || range <= 0.0 {
            return None;
        }
        let [width, height] = [view.frame[2], view.frame[3]].map(f64::from);
        let length = (height * height / (height + range))
            .max(THUMB_LEAST)
            .min(height);
        let top = (height - length) * (f64::from(view.scroll) / range).clamp(0.0, 1.0);
        let right = width - THUMB_APART;
        let thick = if self.grip == Some(tag) {
            THUMB_HELD
        } else {
            THUMB
        };
        Some(Rect::new(right - thick, top, right, top + length))
    }

    /// The scroll view whose thumb is under (x, y), and how far below the
    /// thumb's top that is.
    pub fn thumb_at(&self, x: f32, y: f32) -> Option<(i32, f32)> {
        self.path_at(x, y).into_iter().rev().find_map(|tag| {
            let thumb = self.thumb_of(tag, self.views.get(&tag)?)?;
            let (x, y) = self.within(tag, x, y)?;
            let (x, y) = (f64::from(x), f64::from(y));
            // Up to the edge, and as wide as it gets, whatever it is now.
            let left = thumb.x1 - THUMB_HELD;
            (x >= left && (thumb.y0..thumb.y1).contains(&y)).then_some((tag, (y - thumb.y0) as f32))
        })
    }

    /// Bring the thumb to the mouse, held `grab` dp below its top.
    pub fn drag_thumb(&mut self, tag: i32, grab: f32, x: f32, y: f32) {
        let thumb = self.views.get(&tag).and_then(|view| {
            let room = f64::from(view.frame[3]) - self.thumb_of(tag, view)?.height();
            Some((room as f32, view.scroll))
        });
        let (Some((room, scroll)), Some((_, y))) = (thumb, self.within(tag, x, y)) else {
            return;
        };
        if room > 0.0 {
            let to = (y - grab) / room * self.scroll_range(tag);
            self.drag_scroll(tag, to - scroll);
        }
    }

    fn clamp_scrolls(&mut self) {
        for i in 0..self.scrolls.len() {
            let tag = self.scrolls[i];
            let range = self.scroll_range(tag);
            if let Some(view) = self.views.get_mut(&tag) {
                view.scroll = view.scroll.clamp(0.0, range);
                view.scroll_target = view.scroll_target.clamp(0.0, range);
            }
        }
    }

    /// JS moves a scroll view at once. A glide under way keeps the distance
    /// it had left, so a list correcting an estimate does not cut it short.
    pub fn scroll_by(&mut self, tag: i32, by: f32, to_end: bool) {
        let range = self.scroll_range(tag);
        if let Some(view) = self.views.get_mut(&tag) {
            if to_end {
                view.by_user = false;
                view.scroll = range;
                view.scroll_target = range;
            } else {
                view.scroll = (view.scroll + by).clamp(0.0, range);
                view.scroll_target = (view.scroll_target + by).clamp(0.0, range);
            }
        }
    }

    /// JS shows a row, which the keyboard may have shown already. `smooth`
    /// glides there.
    pub fn scroll_to(&mut self, tag: i32, y: f32, smooth: bool) {
        let range = self.scroll_range(tag);
        if let Some(view) = self.views.get_mut(&tag) {
            view.to_end = 0.0;
            view.by_user = false;
            view.scroll_target = y.clamp(0.0, range);
            if !smooth {
                view.scroll = view.scroll_target;
            }
        }
    }

    /// A drag scrolls `tag` by `by` dp, at once. False at its end.
    pub fn drag_scroll(&mut self, tag: i32, by: f32) -> bool {
        let range = self.scroll_range(tag);
        let Some(view) = self.views.get_mut(&tag) else {
            return false;
        };
        let to = (view.scroll + by).clamp(0.0, range);
        // Asked with no time gone, it only says whether there is a way to go.
        let goes = by == 0.0 || to != view.scroll;
        if to != view.scroll {
            view.by_user = true;
            view.to_end = 0.0;
            view.scroll = to;
            view.scroll_target = to;
        }
        goes
    }

    /// The wheel over (x, y): the innermost scroll view that can still go
    /// that way takes it. `smooth` glides there (a notched wheel).
    pub fn wheel(&mut self, x: f32, y: f32, dy: f32, smooth: bool) -> bool {
        for tag in self.path_at(x, y).into_iter().rev() {
            let range = self.scroll_range(tag);
            let Some(view) = self.views.get_mut(&tag) else {
                continue;
            };
            if view.field.as_mut().is_some_and(|field| field.wheel(dy)) {
                return true;
            }
            let target = (view.scroll_target + dy).clamp(0.0, range);
            if view.kind != Kind::Scroll || target == view.scroll_target {
                continue;
            }
            view.scroll_target = target;
            view.by_user = true;
            view.to_end = 0.0;
            if !smooth {
                view.scroll = target;
            }
            return true;
        }
        false
    }

    /// Advance the glides by `dt` seconds; true while one is under way.
    pub fn glide(&mut self, dt: f32) -> bool {
        let mut moving = false;
        for tag in &self.scrolls {
            let range = self.scroll_range(*tag);
            let Some(view) = self.views.get_mut(tag) else {
                continue;
            };
            if view.to_end > 0.0 {
                view.scroll_target = range;
                if view.scroll == range {
                    view.to_end -= dt;
                }
                moving = true;
            }
            let left = view.scroll_target - view.scroll;
            if left.abs() <= SCROLL_DONE {
                view.scroll = view.scroll_target;
            } else {
                view.scroll += left * (1.0 - (-dt / SCROLL_GLIDE).exp());
                moving = true;
            }
        }
        moving
    }

    pub fn scrolled_by_user(&self, tag: i32) -> bool {
        self.views.get(&tag).is_some_and(|view| view.by_user)
    }

    pub fn offsets(&self) -> Vec<(i32, f32)> {
        self.scrolls
            .iter()
            .filter_map(|t| self.views.get(t).map(|v| (*t, v.scroll)))
            .collect()
    }

    /// What a view holds, from the one drawn first to the one over the others:
    /// in the tree's order, but for a `z-index`.
    pub fn stacked<'a>(&self, view: &'a View) -> Cow<'a, [i32]> {
        let z = |tag: &i32| self.raised.get(tag).copied().unwrap_or(0);
        if self.raised.is_empty() || view.children.iter().all(|tag| z(tag) == 0) {
            return Cow::Borrowed(&view.children);
        }
        let mut order = view.children.clone();
        order.sort_by_key(z);
        Cow::Owned(order)
    }

    /// The views under (x, y), from the root to the deepest. As in a browser,
    /// what a box lets out of it is hit there too, unless the box clips; with
    /// `pointer-events: none`, neither a view nor what it holds is, but for
    /// what takes them back.
    pub fn path_at(&self, x: f32, y: f32) -> Vec<i32> {
        let mut path = Vec::new();
        if let Some(root) = self.root {
            self.descend(root, x, y, false, &mut path);
        }
        path
    }

    /// Adds `tag` and what it holds under (x, y), its parent's coordinates, to
    /// `path`; whether there was any.
    fn descend(&self, tag: i32, x: f32, y: f32, through: bool, path: &mut Vec<i32>) -> bool {
        let Some(view) = self.views.get(&tag) else {
            return false;
        };
        let says = view.says.as_ref();
        let through = says.and_then(|says| says.through).unwrap_or(through);
        // A layer on its way out takes nothing, whatever it holds.
        if !view.animated.visible || (through && says.is_some_and(|says| says.layer)) {
            return false;
        }
        let Some((x, y)) = across(view.place(Affine::IDENTITY), x, y) else {
            return false;
        };
        let covers = view.covers(x, y);
        if !covers && (view.effects.clip || view.kind == Kind::Scroll) {
            return false;
        }
        path.push(tag);
        let within = self
            .stacked(view)
            .iter()
            .rev()
            .any(|child| self.descend(*child, x, y + view.scroll, through, path));
        let hit = within || (covers && !through);
        if !hit {
            path.pop();
        }
        hit
    }
}

/// (x, y) before `place` moved it; None when it shrinks all to nothing.
fn across(place: Affine, x: f32, y: f32) -> Option<(f32, f32)> {
    if place.determinant() == 0.0 {
        return None;
    }
    let point = place.inverse() * Point::new(f64::from(x), f64::from(y));
    Some((point.x as f32, point.y as f32))
}

/// `orbit_host::vector`'s encoding.
fn read_drawing(bytes: &[u8]) -> Option<Drawing> {
    if bytes.is_empty() {
        return Some(Drawing::default());
    }
    let mut r = Reader::new(bytes);
    let view_box = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
    let stretch = r.u8()? == 1;
    let mut shapes = Vec::new();
    for _ in 0..r.i32()? {
        let fill = r.i32()? as u32;
        let rule = match r.u8()? {
            1 => Fill::EvenOdd,
            _ => Fill::NonZero,
        };
        let stroke = r.i32()? as u32;
        let stroke_width = r.f32()?;
        let cap = match r.u8()? {
            1 => Cap::Round,
            2 => Cap::Square,
            _ => Cap::Butt,
        };
        let join = match r.u8()? {
            1 => Join::Round,
            2 => Join::Bevel,
            _ => Join::Miter,
        };
        let miter = r.f32()?;
        // `crisp`: vello antialiases a whole scene or none of it.
        r.u8()?;
        let mut path = BezPath::new();
        for _ in 0..r.i32()? {
            let verb = r.u8()?;
            let mut point = || Some(Point::new(f64::from(r.f32()?), f64::from(r.f32()?)));
            match verb {
                0 => path.move_to(point()?),
                1 => path.line_to(point()?),
                2 => path.curve_to(point()?, point()?, point()?),
                3 => path.quad_to(point()?, point()?),
                4 => path.close_path(),
                _ => return None,
            }
        }
        shapes.push(Shape {
            fill,
            rule,
            stroke,
            stroke_width,
            cap,
            join,
            miter,
            path,
        });
    }
    Some(Drawing {
        view_box,
        stretch,
        shapes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_host::Host;

    fn commit(host: &mut Host, scene: &mut Scene, ops: &str) {
        let mut out = Vec::new();
        host.commit(ops.as_bytes(), &mut out).unwrap();
        scene.apply(&out).unwrap();
    }

    /// A 400 × 800 root (the host's default viewport) holding a 100 dp
    /// header and a scroll view over 2000 dp of content.
    fn page() -> (Host, Scene) {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r##"[["c",1,"RCTView",{"backgroundColor":-1}],
            ["c",2,"RCTView",{"height":100,"borderRadius":8,"shadowBlur":4,"shadowColor":-16777216}],
            ["c",3,"RCTScrollView",{"flex":1}],["c",4,"RCTView",{}],
            ["c",5,"RCTView",{"height":1500}],["c",6,"RCTView",{"height":500}],
            ["c",7,"OrbitVector",{"width":24,"height":24,"vector":{"color":-16777216,"root":
              {"t":"svg","a":{"viewBox":"0 0 24 24"},"c":[{"t":"path","a":{"d":"M4 4L20 20"}}]}}}],
            ["k",1,[2,3]],["k",2,[7]],["k",3,[4]],["k",4,[5,6]],["r",1]]"##,
        );
        (host, scene)
    }

    #[test]
    fn reads_every_op_the_host_writes() {
        let (_, scene) = page();
        assert_eq!(scene.root, Some(1));
        assert_eq!(scene.views[&2].frame, [0.0, 0.0, 400.0, 100.0]);
        assert_eq!(scene.views[&2].look.radius, 8.0);
        assert_eq!(scene.views[&2].effects.shadow[2], 4.0);
        assert_eq!(scene.views[&3].children, [4]);
        assert_eq!(scene.views[&7].drawing.view_box, [0.0, 0.0, 24.0, 24.0]);
        assert_eq!(scene.views[&7].drawing.shapes.len(), 1);
    }

    #[test]
    fn a_view_the_host_drops_is_gone() {
        let (mut host, mut scene) = page();
        commit(&mut host, &mut scene, r#"[["k",1,[2]]]"#);
        assert!(!scene.views.contains_key(&3) && !scene.views.contains_key(&5));
        assert!(scene.offsets().is_empty());
    }

    #[test]
    fn the_wheel_scrolls_within_the_content_and_moves_what_is_hit() {
        let (_, mut scene) = page();
        assert_eq!(scene.scroll_range(3), 1300.0);
        assert_eq!(scene.path_at(10.0, 200.0), [1, 3, 4, 5]);
        scene.wheel(10.0, 200.0, 5000.0, false);
        assert_eq!(scene.offsets(), [(3, 1300.0)]);
        assert_eq!(scene.path_at(10.0, 700.0), [1, 3, 4, 6]);
        // Over the header, nothing scrolls.
        scene.wheel(10.0, 50.0, -100.0, false);
        assert_eq!(scene.offsets(), [(3, 1300.0)]);
    }

    #[test]
    fn the_thumb_is_held_and_takes_the_content_to_its_end() {
        let (_, mut scene) = page();
        let [_, top, width, height] = scene.views[&3].frame;
        let edge = width - 4.0;
        let (tag, grab) = scene.thumb_at(edge, top + 10.0).unwrap();
        assert_eq!((tag, grab), (3, 10.0));
        // Beside it, or under it on the same edge, is the content's.
        assert_eq!(scene.thumb_at(width - 20.0, top + 10.0), None);
        assert_eq!(scene.thumb_at(edge, top + height - 2.0), None);

        // It follows the mouse, off to the side too, and stops at both ends.
        let length = scene.thumb_of(3, &scene.views[&3]).unwrap().height() as f32;
        let half = (height - length) / 2.0;
        scene.drag_thumb(3, grab, 5.0, top + 10.0 + half);
        assert!((scene.views[&3].scroll - 650.0).abs() < 1.0);
        assert!(scene.scrolled_by_user(3));
        assert_eq!(scene.thumb_at(edge, top + 10.0 + half).unwrap().0, 3);
        scene.drag_thumb(3, grab, 5.0, 5000.0);
        assert_eq!(scene.offsets(), [(3, 1300.0)]);
        scene.drag_thumb(3, grab, 5.0, -5000.0);
        assert_eq!(scene.offsets(), [(3, 0.0)]);
    }

    #[test]
    fn a_z_index_goes_over_its_siblings_and_tab_keeps_the_order() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        let props = |more: &str| {
            format!(
                r#""RCTView",{{"position":"absolute","width":50,"height":50,"semantics":{{"press":true}}{more}}}"#
            )
        };
        let (up, plain) = (props(r#","stack":{"z":10}"#), props(""));
        commit(
            &mut host,
            &mut scene,
            &format!(
                r#"[["c",1,"RCTView",{{}}],["c",2,{up}],["c",3,{plain}],["k",1,[2,3]],["r",1]]"#
            ),
        );
        assert_eq!(*scene.stacked(&scene.views[&1]), [3, 2]);
        assert_eq!(scene.path_at(10.0, 10.0), [1, 2]);
        assert_eq!(scene.focusables(), [2, 3]);
        commit(&mut host, &mut scene, r#"[["u",2,{"stack":null}]]"#);
        assert_eq!(scene.path_at(10.0, 10.0), [1, 3]);
    }

    #[test]
    fn what_a_box_lets_out_is_hit_unless_it_clips() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        let out = r#""RCTView",{"position":"absolute","left":120,"width":20,"height":20}"#;
        commit(
            &mut host,
            &mut scene,
            &format!(
                r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{{"width":100,"height":20}}],["c",3,{out}],["k",2,[3]],
                    ["c",4,"RCTView",{{"width":100,"height":20,"overflow":"hidden"}}],["c",5,{out}],
                    ["k",4,[5]],["k",1,[2,4]],["r",1]]"#
            ),
        );
        assert_eq!(scene.path_at(125.0, 10.0), [1, 2, 3]);
        assert_eq!(scene.path_at(110.0, 10.0), [1]);
        assert_eq!(scene.path_at(125.0, 30.0), [1]);
    }

    #[test]
    fn a_notch_glides_to_its_target_and_ends() {
        let (_, mut scene) = page();
        scene.wheel(10.0, 200.0, 100.0, true);
        assert_eq!(scene.offsets(), [(3, 0.0)]);
        let mut frames = 0;
        while scene.glide(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 120);
        }
        assert!(frames > 3);
        assert_eq!(scene.offsets(), [(3, 100.0)]);
    }

    #[test]
    fn a_scroll_is_the_user_s_or_the_app_s() {
        let (_, mut scene) = page();
        scene.scroll_to(3, 80.0, false);
        assert!(!scene.scrolled_by_user(3));
        scene.wheel(10.0, 200.0, 20.0, false);
        assert!(scene.scrolled_by_user(3));
        // A list that corrects its place does not take it over.
        scene.scroll_by(3, 5.0, false);
        assert!(scene.scrolled_by_user(3));
        scene.scroll_to(3, 300.0, true);
        assert!(!scene.scrolled_by_user(3));
        assert_eq!(scene.offsets(), [(3, 105.0)]);
        while scene.glide(1.0 / 60.0) {}
        assert_eq!(scene.offsets(), [(3, 300.0)]);
    }

    #[test]
    fn the_end_is_followed_while_it_moves_away() {
        let (mut host, mut scene) = page();
        assert_eq!(scene.scroll_view(), Some(3));
        scene.glide_by(3, 0.0, f32::MAX);
        for _ in 0..10 {
            scene.glide(1.0 / 60.0);
        }
        commit(&mut host, &mut scene, r#"[["u",5,{"height":3000}]]"#);
        let mut frames = 0;
        while scene.glide(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 240);
        }
        assert_eq!(scene.offsets(), [(3, 2800.0)]);
        // Then what is added below stays below.
        commit(&mut host, &mut scene, r#"[["u",5,{"height":4000}]]"#);
        assert!(!scene.glide(1.0 / 60.0));
        assert_eq!(scene.offsets(), [(3, 2800.0)]);
    }

    #[test]
    fn content_that_shrinks_pulls_the_offset_back() {
        let (mut host, mut scene) = page();
        scene.scroll_by(3, 0.0, true);
        commit(&mut host, &mut scene, r#"[["u",5,{"height":300}]]"#);
        assert_eq!(scene.offsets(), [(3, 100.0)]);
    }

    #[test]
    fn a_motion_value_sent_before_its_view_waits_for_it() {
        let mut scene = Scene::default();
        scene.animate(9, 0, 0.25);
        scene.animate(9, 4, 0.0);
        let mut host = Host::default();
        commit(&mut host, &mut scene, r#"[["c",9,"RCTView",{}],["r",9]]"#);
        assert_eq!(scene.views[&9].animated.opacity, Some(0.25));
        // Hidden: not touchable.
        assert!(scene.path_at(10.0, 10.0).is_empty());
    }

    /// Two fields in a scroll view, the second below what shows, and a
    /// disabled one between them.
    fn form() -> (Host, Scene) {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{"paddingTop":50}],["c",2,"RCTScrollView",{"flex":1}],
            ["c",3,"RCTView",{}],["c",4,"OrbitTextInput",{"height":40,"text":"a","textVersion":0}],
            ["c",5,"OrbitTextInput",{"height":1000,"editable":false,"text":"","textVersion":0}],
            ["c",6,"OrbitTextInput",{"height":40,"text":"b","textVersion":0}],
            ["k",3,[4,5,6]],["k",2,[3]],["k",1,[2]],["r",1]]"#,
        );
        (host, scene)
    }

    #[test]
    fn what_is_scaled_is_hit_where_it_is_drawn() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{}],
            ["c",2,"RCTView",{"width":0,"height":0,"shiftX":10,"finish":{"scale":2}}],
            ["c",3,"RCTView",{"position":"absolute","left":20,"width":30,"height":10}],
            ["k",2,[3]],["k",1,[2]],["r",1]]"#,
        );
        // 10 + 2 × 20 to 10 + 2 × 50, and 20 tall.
        assert_eq!(scene.path_at(49.0, 5.0), [1]);
        assert_eq!(scene.path_at(51.0, 19.0), [1, 2, 3]);
        assert_eq!(scene.path_at(109.0, 5.0), [1, 2, 3]);
        assert_eq!(scene.path_at(111.0, 5.0), [1]);
        assert_eq!(scene.origin_of(3), Some((50.0, 0.0)));
        assert_eq!(scene.within(3, 60.0, 10.0), Some((5.0, 5.0)));
    }

    #[test]
    fn a_field_out_of_sight_is_scrolled_to() {
        let (_, mut scene) = form();
        assert_eq!(scene.focusables(), [4, 6]);
        assert_eq!(scene.origin_of(6), Some((0.0, 1090.0)));
        scene.reveal(6);
        // At the bottom of the 800 dp window, and no further.
        assert_eq!(scene.origin_of(6), Some((0.0, 760.0)));
        scene.reveal(4);
        assert_eq!(scene.origin_of(4), Some((0.0, 50.0)));
    }

    #[test]
    fn a_field_that_goes_away_leaves_the_focus() {
        let (mut host, mut scene) = form();
        scene.focus = Some(4);
        commit(
            &mut host,
            &mut scene,
            r#"[["u",6,{"text":"c","textVersion":1}]]"#,
        );
        assert_eq!(scene.field(6).unwrap().value(), "c");
        assert_eq!(scene.focus, Some(4));
        commit(&mut host, &mut scene, r#"[["k",3,[5,6]]]"#);
        assert_eq!(scene.focus, None);
    }

    #[test]
    fn a_truncated_batch_is_refused() {
        assert_eq!(Scene::default().apply(&[1, 0, 0]), Err(BadOps));
    }

    #[test]
    fn a_key_is_heard_from_the_focus_up_to_the_root() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{}],["c",2,"RCTView",{"height":40,"semantics":{"keys":true}}],
            ["c",3,"RCTView",{"height":20,"semantics":{"tabindex":-1,"id":"in"}}],
            ["c",4,"RCTView",{"height":40,"semantics":{"id":"out"}}],
            ["k",2,[3]],["k",1,[2,4]],["r",1]]"#,
        );
        assert!(scene.hears_keys(Some(3)) && scene.hears_keys(Some(2)));
        assert!(!scene.hears_keys(Some(4)) && !scene.hears_keys(None));
        // What Tab skips, the app can still go to; not what takes no focus.
        assert_eq!(scene.focusable_named("in", false), Some(3));
        assert_eq!(scene.focusable_named("out", false), None);
    }

    #[test]
    fn a_layer_gives_the_keyboard_back_when_it_closes() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{}],["c",2,"RCTView",{"height":40,"semantics":{"press":true}}],
            ["c",10,"RCTView",{"semantics":{"layer":true}}],
            ["c",11,"RCTView",{"height":40,"semantics":{"id":"panel","tabindex":-1}}],
            ["c",12,"RCTView",{"height":9,"semantics":{"press":true,"tabindex":-1}}],
            ["c",13,"RCTView",{"height":9,"semantics":{"press":true}}],
            ["c",20,"RCTView",{"semantics":{"layer":true}}],
            ["c",21,"RCTView",{"height":40,"semantics":{"press":true}}],
            ["k",11,[12,13]],["k",10,[11]],["k",20,[21]],["k",1,[2,10,20]],["r",1]]"#,
        );
        assert_eq!(scene.focusable_named("panel", false), Some(11));
        assert_eq!(scene.focusable_named("panel", true), Some(13));
        for tag in [2, 13, 21] {
            scene.entering(tag);
            scene.focus = Some(tag);
        }
        // The one that had it, once closed: its exit may still play.
        let leaves = r#"[["u",20,{"semantics":{"layer":true,"hidden":true,"through":true}}]]"#;
        commit(&mut host, &mut scene, leaves);
        assert_eq!((scene.focus, scene.back.take()), (None, Some(13)));
        scene.focus = Some(13);
        commit(&mut host, &mut scene, r#"[["k",1,[2,10]]]"#);
        assert_eq!((scene.focus, scene.back.take()), (Some(13), None));
        // Then the other, gone at once: to what is left.
        scene.focus = Some(13);
        commit(&mut host, &mut scene, r#"[["k",1,[2]]]"#);
        assert_eq!(scene.back.take(), Some(2));
    }

    #[test]
    fn a_section_opens_and_moves_what_follows() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        let playing = |name: &str| {
            format!(
                r#"{{"animation":{{"name":"{name}","ms":100,"delay":0,"ease":[0,0,1,1],"count":1}}}}"#
            )
        };
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{"width":100}],["c",2,"RCTView",{"display":"none","overflow":"hidden"}],
            ["c",3,"RCTView",{"height":40}],["c",4,"RCTView",{"height":20}],
            ["k",2,[3]],["k",1,[2,4]],["r",1]]"#,
        );
        let show = |scene: &Scene| {
            let at = |tag: i32| scene.views[&tag].frame;
            (at(2)[3], at(3)[3], at(4)[1])
        };
        let open = playing("accordion-down");
        let open = format!(r#"[["u",2,{{"display":"flex","finish":{open}}}]]"#);
        commit(&mut host, &mut scene, &open);
        assert_eq!(show(&scene), (0.0, 40.0, 0.0));
        scene.play(1.0);
        scene.play(1.05);
        assert_eq!(show(&scene), (20.0, 40.0, 20.0));
        assert!(scene.plays());
        // Closed half way: from there.
        let shut = playing("accordion-up");
        let shut = format!(r#"[["u",2,{{"height":0,"finish":{shut}}}]]"#);
        commit(&mut host, &mut scene, &shut);
        assert_eq!(show(&scene), (20.0, 40.0, 20.0));
        scene.play(2.0);
        scene.play(2.05);
        assert_eq!(show(&scene), (10.0, 40.0, 10.0));
        // A commit that follows moves the rest from where it is.
        commit(&mut host, &mut scene, r#"[["u",4,{"marginTop":10}]]"#);
        assert_eq!(show(&scene).2, 10.0);
        scene.play(2.2);
        assert_eq!(show(&scene), (0.0, 40.0, 10.0));
        assert!(!scene.plays());
    }

    #[test]
    fn what_drags_the_window_leaves_its_buttons_alone() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{}],
            ["c",2,"RCTView",{"height":40,"flexDirection":"row","semantics":{"drag":true}}],
            ["c",3,"RCTView",{"width":40,"height":40}],
            ["c",4,"RCTView",{"width":40,"height":40,"semantics":{"role":"button","disabled":true}}],
            ["k",2,[3,4]],["k",1,[2]],["r",1]]"#,
        );
        assert!(scene.drags_at(20.0, 20.0));
        assert!(!scene.drags_at(60.0, 20.0));
        assert!(scene.drags_at(90.0, 20.0));
        assert!(!scene.drags_at(20.0, 60.0));
    }

    #[test]
    fn the_mouse_goes_through_what_says_so() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{"width":100}],["c",2,"RCTView",{"height":40}],
            ["c",3,"RCTView",{"position":"absolute","top":0,"left":0,"width":100,"height":40,"semantics":{"through":true}}],
            ["c",4,"RCTView",{"height":40}],["k",3,[4]],["k",1,[2,3]],["r",1]]"#,
        );
        assert_eq!(scene.path_at(5.0, 5.0), [1, 2]);
        // What it holds may take the mouse back, on itself alone.
        commit(
            &mut host,
            &mut scene,
            r#"[["u",4,{"width":50,"semantics":{"through":false}}]]"#,
        );
        assert_eq!(scene.path_at(5.0, 5.0), [1, 3, 4]);
        assert_eq!(scene.path_at(70.0, 5.0), [1, 2]);
        // Nor is a layer the app's page.
        assert_eq!(scene.page(), Some(1));
        commit(
            &mut host,
            &mut scene,
            r#"[["u",3,{"semantics":{"layer":true}}]]"#,
        );
        assert_eq!(scene.page(), Some(2));
        // Nor does anything in a layer on its way out take it.
        commit(
            &mut host,
            &mut scene,
            r#"[["u",3,{"semantics":{"layer":true,"through":true}}]]"#,
        );
        assert_eq!(scene.path_at(5.0, 5.0), [1, 2]);
    }

    #[test]
    fn a_link_in_a_text_is_found_on_its_words_only() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{"width":120,"height":40,"fontSize":16,"lineHeight":20}],
            ["c",5,"RCTRawText",{"text":"See this "}],["c",7,"RCTVirtualText",{"semantics":{"role":"link","press":true}}],
            ["c",9,"RCTRawText",{"text":"very long link"}],["c",11,"RCTRawText",{"text":" there"}],
            ["k",7,[9]],["k",3,[5,7,11]],["k",1,[3]],["r",1]]"#,
        );
        let link = &scene.views[&7];
        assert_eq!(link.plain(), "very long link");
        assert_eq!(link.boxes.len(), 2, "{:?}", link.boxes);
        let [x, y, w, h] = link.frame;
        assert!(x == 0.0 && y == 0.0 && w > 80.0 && h == 40.0);
        let first = link.boxes[0];
        assert!(first[0] > 50.0);
        assert_eq!(scene.path_at(first[0] + 3.0, 10.0), [1, 3, 7]);
        // In its frame, and before its first word.
        assert_eq!(scene.path_at(5.0, 10.0), [1, 3]);
        assert_eq!(scene.path_at(5.0, 30.0), [1, 3, 7]);
        assert_eq!(scene.focusables(), [7]);
        // It moves with the words before it, and goes with its text.
        commit(&mut host, &mut scene, r#"[["u",5,{"text":""}]]"#);
        assert_eq!(scene.path_at(5.0, 10.0), [1, 3, 7]);
        scene.focus = Some(7);
        commit(&mut host, &mut scene, r#"[["k",1,[]]]"#);
        assert!(scene.focus.is_none() && !scene.views.contains_key(&7));
    }

    #[test]
    fn a_mark_is_coloured_and_a_monospaced_text_is_even() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{"alignItems":"flex-start"}],["c",3,"RCTText",{"fontSize":16,"fontFamily":"monospace"}],
            ["c",5,"RCTVirtualText",{"semantics":{},"backgroundColor":-65536,"borderRadius":4}],
            ["c",7,"RCTRawText",{"text":"iii"}],["c",9,"RCTVirtualText",{"semantics":{}}],
            ["c",11,"RCTRawText",{"text":"MMM"}],
            ["k",5,[7]],["k",9,[11]],["k",3,[5,9]],["k",1,[3]],["r",1]]"#,
        );
        let (mark, plain) = (&scene.views[&5], &scene.views[&9]);
        assert_eq!((mark.look.background, mark.look.radius), (0xffff_0000, 4.0));
        assert_eq!(plain.look.background, 0);
        let (thin, wide) = (mark.frame[2], plain.frame[2]);
        assert!((thin - wide).abs() < 0.1 && thin > 20.0, "{thin} {wide}");
        // A colour that leaves is no longer painted.
        commit(
            &mut host,
            &mut scene,
            r#"[["u",5,{"backgroundColor":null}]]"#,
        );
        assert_eq!(scene.views[&5].look.background, 0);
    }

    #[test]
    fn a_toolbar_is_one_stop_and_arrows_go_along_it() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        let button = r#""RCTView",{"height":20,"semantics":{"press":true}}"#;
        let off = r#""RCTView",{"height":20,"semantics":{"press":true,"disabled":true}}"#;
        let bar = r#""RCTView",{"semantics":{"role":"toolbar"}}"#;
        commit(
            &mut host,
            &mut scene,
            &format!(
                r#"[["c",1,"RCTView",{{}}],["c",2,{button}],["c",3,{bar}],["c",4,{button}],["c",5,{off}],
                ["c",6,{button}],["c",7,{button}],["k",3,[4,5,6]],["k",1,[2,3,7]],["r",1]]"#
            ),
        );
        assert_eq!(scene.focusables(), [2, 4, 7]);
        scene.focus = Some(2);
        assert_eq!(scene.along_toolbar(NamedKey::ArrowRight), None);
        scene.focus = scene.after_focus(false);
        assert_eq!(scene.along_toolbar(NamedKey::ArrowDown), None);
        assert_eq!(scene.along_toolbar(NamedKey::ArrowLeft), Some(6));
        scene.focus = scene.along_toolbar(NamedKey::ArrowRight);
        assert_eq!(scene.focus, Some(6));
        // Tab leaves it, and comes back where it was left.
        assert_eq!(scene.after_focus(false), Some(7));
        assert_eq!(scene.after_focus(true), Some(2));
        scene.focus = Some(7);
        assert_eq!(scene.after_focus(true), Some(6));
        scene.focus = Some(6);
        assert_eq!(scene.along_toolbar(NamedKey::Home), Some(4));
        commit(
            &mut host,
            &mut scene,
            r#"[["u",3,{"semantics":{"role":"toolbar","vertical":true}}]]"#,
        );
        assert_eq!(scene.along_toolbar(NamedKey::ArrowRight), None);
        assert_eq!(scene.along_toolbar(NamedKey::ArrowDown), Some(4));
    }

    #[test]
    fn tab_goes_on_from_what_it_skips() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(
            &mut host,
            &mut scene,
            r#"[["c",1,"RCTView",{}],
            ["c",2,"RCTView",{"height":20,"semantics":{"tabindex":0}}],
            ["c",3,"RCTView",{"height":20,"semantics":{"tabindex":-1,"press":true}}],
            ["c",4,"RCTView",{"height":20,"semantics":{"tabindex":0}}],
            ["k",1,[2,3,4]],["r",1]]"#,
        );
        assert_eq!(
            (scene.focusables(), scene.reachable()),
            (vec![2, 4], vec![2, 3, 4])
        );
        let mut after = |focus, back| {
            scene.focus = focus;
            scene.after_focus(back)
        };
        assert_eq!(
            (after(Some(3), false), after(Some(3), true)),
            (Some(4), Some(2))
        );
        assert_eq!(
            (after(Some(4), false), after(Some(2), true)),
            (Some(2), Some(4))
        );
        assert_eq!((after(None, false), after(None, true)), (Some(2), Some(4)));
    }

    #[test]
    fn each_window_has_its_own_root_and_keyboard() {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        let button = |window: &str| {
            format!(
                r#""RCTView",{{"width":100,"height":100,"semantics":{{"press":true,"id":"{window}"}}}}"#
            )
        };
        let (a, b, c) = (button("a"), button("b"), button("c"));
        let first = format!(
            r#"[["c",1,"RCTView",{{}}],["c",2,{a}],["c",3,"RCTView",
            {{"position":"absolute","left":0,"top":0,"width":900,"height":300,"semantics":{{"window":7}}}}],
            ["c",4,{b}],["c",5,{c}],["k",1,[2,3]],["k",3,[4,5]],["r",1]]"#
        );
        commit(&mut host, &mut scene, &first);
        let mut other = Sight::of(7);
        // The app's own window shows nothing of the other one.
        assert_eq!(scene.path_at(10.0, 10.0), [1, 2]);
        assert!(scene.path_at(10.0, 150.0).iter().all(|tag| *tag == 1));
        assert_eq!(scene.focusables(), [2]);
        scene.focus = Some(2);
        scene.swap(&mut other);
        assert_eq!((scene.root, scene.focus), (Some(3), None));
        assert_eq!(scene.path_at(10.0, 150.0), [3, 5]);
        assert_eq!(scene.focusables(), [4, 5]);
        assert_eq!(scene.focusable_named("a", false), None);
        scene.focus = Some(5);
        scene.swap(&mut other);
        assert_eq!((scene.root, scene.focus), (Some(1), Some(2)));
        // What had the keyboard in the other one goes, then the window does.
        let mut out = Vec::new();
        host.commit(br#"[["k",3,[4]]]"#, &mut out).unwrap();
        scene.apply_for(&out, &mut [&mut other]).unwrap();
        assert_eq!((scene.focus, other.focus), (Some(2), None));
        commit(&mut host, &mut scene, r#"[["k",1,[2]]]"#);
        assert!(scene.windows.is_empty());
        assert_eq!(scene.path_at(10.0, 10.0), [1, 2]);
        scene.swap(&mut other);
        assert_eq!(scene.root, None);
    }
}
