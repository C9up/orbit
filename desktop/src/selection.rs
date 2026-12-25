//! The texts selected outside the fields: with the mouse, across the texts of
//! a page or of what scrolls, in the tree's order. All here, without JS.
//!
//! A list unbuilds the rows that leave the screen: what was selected of them
//! is kept, to be copied, and found again when they are built anew.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;

use vello::kurbo::{Affine, Point, Rect};

use crate::scene::{Kind, Scene, View};
use crate::text;

/// How much a press selects, and a drag after it goes by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Character,
    Word,
    Paragraph,
}

/// A selected text, or its selected part.
struct Piece {
    /// `None` once its row is unbuilt.
    tag: Option<i32>,
    text: String,
    range: Range<usize>,
    /// Between it and the one before.
    gap: &'static str,
    /// It was on screen when last looked at: gone from there, it was removed.
    seen: bool,
}

pub struct Picked {
    /// The scroll view, the layer or the page it stays in.
    scope: i32,
    /// In reading order.
    pieces: Vec<Piece>,
    /// Where it began: in the first piece or the last, and what of it.
    from_first: bool,
    start: Range<usize>,
    marks: HashMap<i32, Range<usize>>,
}

/// A text the mouse can select.
struct Found {
    tag: i32,
    place: Affine,
    bounds: Rect,
    /// What of it is on screen, when some is.
    shown: Option<Rect>,
    /// The table's cell it is in.
    cell: Option<i32>,
}

#[derive(Default)]
struct Page {
    texts: Vec<Found>,
    /// The texts each view holds.
    under: HashMap<i32, Range<usize>>,
}

/// What a walk down the tree carries.
#[derive(Clone, Copy)]
struct Walk {
    place: Affine,
    visible: Rect,
    selects: bool,
    cell: Option<i32>,
}

impl Page {
    fn position(&self, tag: i32) -> Option<usize> {
        self.texts.iter().position(|found| found.tag == tag)
    }

    fn walk(&mut self, scene: &Scene, tag: i32, mut at: Walk) {
        let Some(view) = scene.views.get(&tag) else {
            return;
        };
        let says = view.says.as_deref();
        if !view.animated.visible || says.is_some_and(|says| says.hidden) {
            return;
        }
        at.selects = selects(view, at.selects);
        if says.is_some_and(|says| says.cell()) {
            at.cell = Some(tag);
        }
        at.place = view.place(at.place);
        let size = Rect::new(0.0, 0.0, view.frame[2].into(), view.frame[3].into());
        let bounds = at.place.transform_rect_bbox(size);
        // `sr-only`: neither it nor what it holds is shown.
        if view.effects.clip && size.width() <= 1.0 && size.height() <= 1.0 {
            return;
        }
        let from = self.texts.len();
        if view.kind == Kind::Text {
            if at.selects && size.area() > 0.0 {
                self.texts.push(Found {
                    tag,
                    place: at.place,
                    bounds,
                    shown: Some(bounds.intersect(at.visible)).filter(|shown| shown.area() > 0.0),
                    cell: at.cell,
                });
            }
        } else {
            if view.effects.clip || view.kind == Kind::Scroll {
                at.visible = at.visible.intersect(bounds);
            }
            at.place *= Affine::translate((0.0, -f64::from(view.scroll)));
            for child in &view.children {
                self.walk(scene, *child, at);
            }
        }
        self.under.insert(tag, from..self.texts.len());
    }
}

/// Whether the texts in a view can be selected, from whether those of its
/// parent can: the words of a button cannot, unless the app says so.
fn selects(view: &View, parent: bool) -> bool {
    let Some(says) = view.says.as_deref() else {
        return parent;
    };
    says.select.unwrap_or(parent && !says.control())
}

/// What stands between two texts that follow each other, once copied.
fn gap(a: &Found, b: &Found) -> &'static str {
    let (of, on) = (a.bounds, b.bounds);
    let shared = of.y1.min(on.y1) - of.y0.max(on.y0);
    let beside = on.x0 >= of.x0 && shared > of.height().min(on.height()) / 2.0;
    if !beside {
        "\n"
    } else if a.cell != b.cell {
        "\t"
    } else if on.x0 - of.x1 < 1.0 {
        ""
    } else {
        " "
    }
}

impl Picked {
    /// There is something in it.
    fn any(&self) -> bool {
        self.pieces.iter().any(|piece| !piece.range.is_empty())
    }

    fn mark(&mut self) {
        let marks = self.pieces.iter().filter(|piece| !piece.range.is_empty());
        self.marks = marks
            .filter_map(|piece| Some((piece.tag?, piece.range.clone())))
            .collect();
    }

    fn start_piece(&self) -> usize {
        if self.from_first {
            0
        } else {
            self.pieces.len() - 1
        }
    }

    /// Follow the texts: one that changed where it is selected, or left while
    /// it showed, is no longer what the user chose. False when nothing is left.
    fn follow(&mut self, scene: &Scene, page: &Page) -> bool {
        let start = self.start_piece();
        let mut kept = Vec::with_capacity(self.pieces.len());
        for (index, mut piece) in std::mem::take(&mut self.pieces).into_iter().enumerate() {
            let found = piece.tag.and_then(|tag| page.position(tag));
            match (piece.tag, found) {
                (Some(tag), Some(_)) => {
                    let now = scene.views.get(&tag).map(View::plain).unwrap_or_default();
                    if now != piece.text {
                        let chosen = &piece.text[piece.range.clone()];
                        if now.get(piece.range.clone()) != Some(chosen) {
                            return false;
                        }
                        piece.text = now;
                    }
                }
                (Some(_), None) if piece.seen => {
                    if index == start {
                        return false;
                    }
                    continue;
                }
                _ => piece.tag = None,
            }
            kept.push(piece);
        }
        self.pieces = kept;
        self.find_again(scene, page);
        self.mark();
        true
    }

    /// The rows built anew next to those still there, or on their own.
    fn find_again(&mut self, scene: &Scene, page: &Page) {
        if self.pieces.iter().all(|piece| piece.tag.is_some()) {
            return;
        }
        let texts: Vec<String> = page
            .texts
            .iter()
            .map(|found| scene.views.get(&found.tag).map(View::plain))
            .map(Option::unwrap_or_default)
            .collect();
        if self.pieces.iter().all(|piece| piece.tag.is_none()) {
            let run = |piece: usize, text: usize| {
                let pairs = self.pieces[piece..].iter().zip(&texts[text..]);
                pairs
                    .take_while(|(piece, text)| piece.text == **text)
                    .count()
            };
            let pairs = (0..self.pieces.len()).flat_map(|p| (0..texts.len()).map(move |t| (p, t)));
            let best = pairs.max_by_key(|(piece, text)| run(*piece, *text));
            let Some((piece, text)) = best.filter(|(piece, text)| run(*piece, *text) > 0) else {
                return;
            };
            self.pieces[piece].tag = Some(page.texts[text].tag);
        }
        let last = self.pieces.len() - 1;
        let steps = (1..=last)
            .map(|at| (at - 1, at, true))
            .chain((0..last).rev().map(|at| (at + 1, at, false)));
        for (beside, at, after) in steps {
            if self.pieces[at].tag.is_some() {
                continue;
            }
            let known = self.pieces[beside].tag.and_then(|tag| page.position(tag));
            let next = known.and_then(|known| {
                if after {
                    Some(known + 1)
                } else {
                    known.checked_sub(1)
                }
            });
            if let Some(next) = next.filter(|n| texts.get(*n) == Some(&self.pieces[at].text)) {
                self.pieces[at].tag = Some(page.texts[next].tag);
            }
        }
    }
}

impl Scene {
    fn page_of(&self, scope: i32) -> Page {
        let mut page = Page::default();
        let Some(path) = self.path_to(scope) else {
            return page;
        };
        let mut at = Walk {
            place: Affine::IDENTITY,
            visible: Rect::new(-1e9, -1e9, 1e9, 1e9),
            selects: true,
            cell: None,
        };
        for above in path.iter().filter(|tag| **tag != scope) {
            let Some(view) = self.views.get(above) else {
                return page;
            };
            at.selects = selects(view, at.selects);
            at.place = view.place(at.place) * Affine::translate((0.0, -f64::from(view.scroll)));
        }
        page.walk(self, scope, at);
        page
    }

    fn piece(&self, page: &Page, at: usize, range: impl FnOnce(usize) -> Range<usize>) -> Piece {
        let found = &page.texts[at];
        let text = self.views.get(&found.tag).map(View::plain);
        let text = text.unwrap_or_default();
        Piece {
            tag: Some(found.tag),
            range: range(text.len()),
            text,
            gap: if at == 0 {
                ""
            } else {
                gap(&page.texts[at - 1], found)
            },
            seen: found.shown.is_some(),
        }
    }

    /// Whether a drag from (x, y) selects. `takes_drag`: the app does
    /// something else with one there, which only `select-text` overrides.
    pub fn selects_at(&self, x: f32, y: f32, takes_drag: bool) -> bool {
        let mut able = true;
        let mut asked = false;
        for tag in self.path_at(x, y) {
            let Some(view) = self.views.get(&tag) else {
                return false;
            };
            if view.field.is_some() {
                return false;
            }
            able = selects(view, able);
            if let Some(select) = view.says.as_ref().and_then(|says| says.select) {
                asked = select;
            }
        }
        able && (asked || !takes_drag)
    }

    /// Whether (x, y) is on a text, or on an element in one.
    pub fn on_text(&self, x: f32, y: f32) -> bool {
        let on = self
            .path_at(x, y)
            .last()
            .and_then(|tag| self.views.get(tag));
        on.is_some_and(|view| matches!(view.kind, Kind::Text | Kind::Run))
    }

    /// The colour of the text at (x, y), else of the first one selected.
    pub fn ink_near(&mut self, x: f32, y: f32) -> Option<u32> {
        let path = self.path_at(x, y);
        let is_text = |tag: &i32| self.views.get(tag).is_some_and(|v| v.kind == Kind::Text);
        let under = path.into_iter().rev().find(is_text);
        let first = || {
            self.picked
                .as_ref()?
                .pieces
                .iter()
                .find_map(|piece| piece.tag)
        };
        let tag = under.or_else(first)?;
        self.views.get_mut(&tag)?.ink()
    }

    /// What a selection begun at (x, y) stays in: what scrolls there, else the
    /// layer or the page.
    fn scope_at(&self, x: f32, y: f32) -> Option<i32> {
        let path = self.path_at(x, y);
        let scope = path.iter().rev().find(|tag| {
            self.views.get(tag).is_some_and(|view| {
                let layer = view.says.as_ref().is_some_and(|says| says.layer);
                layer || (view.kind == Kind::Scroll && self.scroll_range(**tag) > 0.0)
            })
        });
        scope.copied().or_else(|| self.page())
    }

    /// The text nearest to (x, y) among those of what is there, and what
    /// `unit` selects of it.
    fn spot(&mut self, page: &Page, x: f32, y: f32, unit: Unit) -> Option<(i32, Range<usize>)> {
        let path = self.path_at(x, y);
        let mut held = path.iter().rev().filter_map(|tag| page.under.get(tag));
        let (px, py) = (f64::from(x), f64::from(y));
        let off = |low: f64, high: f64, at: f64| (low - at).max(at - high).max(0.0);
        let far = |found: &Found| {
            let b = found.shown?;
            Some((off(b.y0, b.y1, py), off(b.x0, b.x1, px)))
        };
        let nearest = |held: &Range<usize>| {
            let texts = page.texts[held.clone()].iter();
            texts
                .filter_map(|found| Some((far(found)?, found)))
                .min_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(Ordering::Equal))
        };
        let (_, found) = held
            .find_map(nearest)
            .or_else(|| nearest(&(0..page.texts.len())))?;
        if found.place.determinant() == 0.0 {
            return None;
        }
        let at = found.place.inverse() * Point::new(px, py);
        let view = self.views.get_mut(&found.tag)?;
        let whole = view.plain();
        let height = f64::from(view.frame[3]);
        // Its words from the corner of its padding.
        let [left, top, ..] = view.inset;
        let (x, y) = (at.x as f32 - left, at.y as f32 - top);
        let layout = view.text()?;
        // Above it or under it, as at its start or its end.
        let byte = if at.y < 0.0 {
            0
        } else if at.y > height {
            whole.len()
        } else {
            text::byte_at(layout, x, y)
        };
        let range = match unit {
            Unit::Character => byte..byte,
            Unit::Word => text::word_at(layout, x, y),
            Unit::Paragraph => {
                let start = whole[..byte].rfind('\n').map_or(0, |at| at + 1);
                let end = whole[byte..].find('\n').map_or(whole.len(), |at| byte + at);
                start..end
            }
        };
        Some((found.tag, range))
    }

    /// Begin a selection at (x, y), with nothing in it for a `Character`.
    pub fn pick(&mut self, x: f32, y: f32, unit: Unit) {
        self.picked = None;
        let Some(scope) = self.scope_at(x, y) else {
            return;
        };
        let page = self.page_of(scope);
        let Some((tag, start)) = self.spot(&page, x, y, unit) else {
            return;
        };
        let Some(at) = page.position(tag) else { return };
        let piece = self.piece(&page, at, |_| start.clone());
        let mut picked = Picked {
            scope,
            pieces: vec![piece],
            from_first: true,
            start,
            marks: HashMap::new(),
        };
        picked.mark();
        self.picked = Some(picked);
    }

    /// Take the selection to (x, y) from where it began. False when there is
    /// none to take there.
    pub fn pick_to(&mut self, x: f32, y: f32, unit: Unit) -> bool {
        let Some(mut picked) = self.picked.take() else {
            return false;
        };
        let (mut x, mut y) = (x, y);
        let scrolls = |view: &&View| view.kind == Kind::Scroll;
        if self.views.get(&picked.scope).filter(scrolls).is_some() {
            if let Some(b) = self.bounds_of(picked.scope) {
                x = x.clamp(b.x0 as f32, (b.x1 as f32 - 0.5).max(b.x0 as f32));
                y = y.clamp(b.y0 as f32, (b.y1 as f32 - 0.5).max(b.y0 as f32));
            }
        }
        let page = self.page_of(picked.scope);
        let to = self.spot(&page, x, y, unit);
        let went = to.is_some_and(|(tag, range)| self.extend(&mut picked, &page, tag, range));
        picked.mark();
        self.picked = Some(picked);
        went
    }

    fn extend(&self, picked: &mut Picked, page: &Page, tag: i32, to: Range<usize>) -> bool {
        let Some(head) = page.position(tag) else {
            return false;
        };
        let live = |piece: &Piece| piece.tag.and_then(|tag| page.position(tag));
        let start = picked.start.clone();
        let Some(anchor) = live(&picked.pieces[picked.start_piece()]) else {
            return self.extend_from_unbuilt(picked, page, head, to);
        };
        if anchor == head {
            picked.from_first = to.start >= start.start;
            let range = start.start.min(to.start)..start.end.max(to.end);
            picked.pieces = vec![self.piece(page, head, |_| range)];
            return true;
        }
        picked.from_first = anchor < head;
        let (low, high, first, last) = if anchor < head {
            (anchor, head, start.start, to.end)
        } else {
            (head, anchor, to.start, start.end)
        };
        picked.pieces = (low..=high)
            .map(|at| {
                self.piece(page, at, |len| {
                    let from = if at == low { first } else { 0 };
                    from..if at == high { last } else { len }
                })
            })
            .collect();
        true
    }

    /// The row it began in is unbuilt: what is known of it and of those after
    /// it stays, and the rest is made again.
    fn extend_from_unbuilt(
        &self,
        picked: &mut Picked,
        page: &Page,
        head: usize,
        to: Range<usize>,
    ) -> bool {
        let live = |piece: &Piece| piece.tag.and_then(|tag| page.position(tag));
        let count = picked.pieces.len();
        if picked.from_first {
            let known = picked.pieces.iter().enumerate();
            let Some((kept, from)) = known.filter_map(|(at, p)| Some((at, live(p)?))).next() else {
                return false;
            };
            if head < from {
                return true;
            }
            let gap = picked.pieces[kept].gap;
            picked.pieces.truncate(kept);
            for (at, piece) in picked.pieces.iter_mut().enumerate() {
                let from = if at == 0 { picked.start.start } else { 0 };
                piece.range = from..piece.text.len();
            }
            picked.pieces.extend((from..=head).map(|at| {
                let mut piece =
                    self.piece(page, at, |len| 0..if at == head { to.end } else { len });
                if at == from {
                    piece.gap = gap;
                }
                piece
            }));
        } else {
            let known = picked.pieces.iter().enumerate().rev();
            let Some((kept, from)) = known.filter_map(|(at, p)| Some((at, live(p)?))).next() else {
                return false;
            };
            if head > from {
                return true;
            }
            let mut after = picked.pieces.split_off(kept + 1);
            for (at, piece) in after.iter_mut().enumerate() {
                let end = if kept + 1 + at == count - 1 {
                    picked.start.end
                } else {
                    piece.text.len()
                };
                piece.range = 0..end;
            }
            picked.pieces = (head..=from)
                .map(|at| self.piece(page, at, |len| if at == head { to.start } else { 0 }..len))
                .chain(after)
                .collect();
        }
        true
    }

    /// Select all the texts of the last modal opened, or of the page.
    pub fn pick_all(&mut self) {
        let modal = self.front();
        let Some(scope) = (if modal == self.root {
            self.page()
        } else {
            modal
        }) else {
            return;
        };
        let page = self.page_of(scope);
        let pieces: Vec<Piece> = (0..page.texts.len())
            .map(|at| self.piece(&page, at, |len| 0..len))
            .collect();
        self.picked = pieces
            .first()
            .map(|first| first.range.clone())
            .map(|start| {
                let mut picked = Picked {
                    scope,
                    pieces,
                    from_first: true,
                    start,
                    marks: HashMap::new(),
                };
                picked.mark();
                picked
            });
    }

    /// Something is selected.
    pub fn has_picked(&self) -> bool {
        self.picked.as_ref().is_some_and(Picked::any)
    }

    /// The scroll view the selection stays in.
    pub fn picked_in(&self) -> Option<i32> {
        let scope = self.picked.as_ref()?.scope;
        let kind = self.views.get(&scope).map(|view| view.kind);
        (kind == Some(Kind::Scroll)).then_some(scope)
    }

    /// What is selected of a text.
    pub fn picked_of(&self, tag: i32) -> Option<Range<usize>> {
        self.picked.as_ref()?.marks.get(&tag).cloned()
    }

    /// The selected text, as it is copied.
    pub fn picked_text(&self) -> Option<String> {
        let picked = self.picked.as_ref().filter(|picked| picked.any())?;
        let chosen = picked.pieces.iter().filter(|piece| !piece.range.is_empty());
        let mut out = String::new();
        for piece in chosen {
            if !out.is_empty() {
                out.push_str(piece.gap);
            }
            out.push_str(&piece.text[piece.range.clone()]);
        }
        Some(out)
    }

    /// Before the tree changes: which selected texts show.
    pub fn look_at_picked(&mut self) {
        let Some(mut picked) = self.picked.take() else {
            return;
        };
        let page = self.page_of(picked.scope);
        let seen: HashMap<i32, bool> = page
            .texts
            .iter()
            .map(|f| (f.tag, f.shown.is_some()))
            .collect();
        for piece in &mut picked.pieces {
            piece.seen = piece.tag.and_then(|tag| seen.get(&tag)).copied() == Some(true);
        }
        self.picked = Some(picked);
    }

    /// After it did.
    pub fn follow_picked(&mut self) {
        let Some(mut picked) = self.picked.take() else {
            return;
        };
        if !self.views.contains_key(&picked.scope) {
            return;
        }
        let page = self.page_of(picked.scope);
        if picked.follow(self, &page) {
            self.picked = Some(picked);
        }
    }

    /// The box around a view, in the window.
    pub fn bounds_of(&self, tag: i32) -> Option<Rect> {
        let [_, _, w, h] = self.views.get(&tag)?.frame.map(f64::from);
        let place = self.place_of(tag)?;
        Some(place.transform_rect_bbox(Rect::new(0.0, 0.0, w, h)))
    }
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

    /// A text of 20 dp lines, and its words: tags `tag` and `tag + 1`.
    fn line(tag: i32, more: &str, words: &str) -> String {
        format!(
            r#"["c",{tag},"RCTText",{{"height":20,"fontSize":16,"lineHeight":20{more}}}],
            ["c",{0},"RCTRawText",{{"text":"{words}"}}],["k",{tag},[{0}]]"#,
            tag + 1
        )
    }

    fn mounted(ops: &str) -> (Host, Scene) {
        let (mut host, mut scene) = (Host::default(), Scene::default());
        commit(&mut host, &mut scene, ops);
        (host, scene)
    }

    /// Two paragraphs, a button between them, and one not to be selected.
    fn page() -> (Host, Scene) {
        mounted(&format!(
            r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{{}}],{},
            ["c",20,"RCTView",{{"semantics":{{"role":"button","press":true}}}}],{},["k",20,[21]],{},
            ["c",40,"RCTView",{{"semantics":{{"select":false}}}}],{},["k",40,[41]],
            ["k",2,[10,20,30,40]],["k",1,[2]],["r",1]]"#,
            line(10, "", "One two three"),
            line(21, "", "Press"),
            line(30, "", "Four five six"),
            line(41, "", "Seven"),
        ))
    }

    fn sweep(scene: &mut Scene, from: (f32, f32), to: (f32, f32)) -> Option<String> {
        scene.pick(from.0, from.1, Unit::Character);
        scene.pick_to(to.0, to.1, Unit::Character);
        scene.picked_text()
    }

    #[test]
    fn a_drag_goes_across_texts_either_way_and_leaves_controls_out() {
        let (_, mut scene) = page();
        let all = Some("One two three\nFour five six".to_owned());
        assert_eq!(sweep(&mut scene, (0.0, 10.0), (390.0, 50.0)), all);
        assert_eq!(sweep(&mut scene, (390.0, 50.0), (0.0, 10.0)), all);
        assert!(scene.picked_of(10).is_some() && scene.picked_of(21).is_none());
        // Past the last one that can be, as to its end.
        assert_eq!(
            sweep(&mut scene, (0.0, 50.0), (0.0, 790.0)).unwrap(),
            "Four five six"
        );
        assert!(scene.selects_at(5.0, 10.0, false));
        assert!(!scene.selects_at(5.0, 30.0, false) && !scene.selects_at(5.0, 70.0, false));
        assert!(!scene.selects_at(5.0, 10.0, true));
    }

    #[test]
    fn a_click_selects_nothing_twice_a_word_three_times_all_of_it() {
        let (_, mut scene) = page();
        scene.pick(40.0, 10.0, Unit::Character);
        assert!(!scene.has_picked() && scene.picked_text().is_none());
        scene.pick(40.0, 10.0, Unit::Word);
        assert_eq!(scene.picked_text().unwrap(), "two");
        // Dragged on, by words, and back over where it began.
        scene.pick_to(75.0, 10.0, Unit::Word);
        assert_eq!(scene.picked_text().unwrap(), "two three");
        scene.pick_to(5.0, 10.0, Unit::Word);
        assert_eq!(scene.picked_text().unwrap(), "One two");
        scene.pick(40.0, 10.0, Unit::Paragraph);
        assert_eq!(scene.picked_text().unwrap(), "One two three");
        scene.pick_all();
        assert_eq!(scene.picked_text().unwrap(), "One two three\nFour five six");
    }

    #[test]
    fn what_is_beside_is_copied_on_a_line_and_cells_apart() {
        let cell = r#""RCTView",{"width":90,"semantics":{"role":"cell"}}"#;
        let (_, mut scene) = mounted(&format!(
            r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{{"flexDirection":"row"}}],{},{},
            ["c",3,"RCTView",{{"flexDirection":"row"}}],["c",4,{cell}],["c",5,{cell}],{},{},
            ["k",4,[30]],["k",5,[40]],["k",3,[4,5]],["k",2,[10,20]],["k",1,[2,3]],["r",1]]"#,
            line(10, r#","marginRight":8"#, "Ann"),
            line(20, "", "12:30"),
            line(30, "", "a"),
            line(40, "", "b"),
        ));
        scene.pick_all();
        assert_eq!(scene.picked_text().unwrap(), "Ann 12:30\na\tb");
    }

    #[test]
    fn it_follows_a_text_that_grows_and_drops_one_that_changes_or_goes() {
        let (mut host, mut scene) = page();
        let one = |scene: &mut Scene| sweep(scene, (0.0, 10.0), (390.0, 10.0));
        one(&mut scene);
        commit(
            &mut host,
            &mut scene,
            r#"[["u",11,{"text":"One two three four"}]]"#,
        );
        assert_eq!(scene.picked_text().unwrap(), "One two three");
        commit(&mut host, &mut scene, r#"[["u",11,{"text":"Other"}]]"#);
        assert!(!scene.has_picked());
        one(&mut scene);
        commit(&mut host, &mut scene, r#"[["k",2,[20,30,40]]]"#);
        assert!(!scene.has_picked());
    }

    /// A list as orbit's own: the rows in sight are built, over a spacer.
    fn rows(from: i32, to: i32) -> String {
        let built: Vec<String> = (from..to)
            .map(|row| line(100 + row * 2, "", &format!("Row {row}")))
            .collect();
        let tags: Vec<String> = (from..to).map(|row| (100 + row * 2).to_string()).collect();
        format!(
            r#"{},["u",5,{{"height":{}}}],["k",4,[5,{},6]]"#,
            built.join(","),
            from * 20,
            tags.join(",")
        )
    }

    #[test]
    fn rows_unbuilt_as_a_drag_scrolls_are_kept_and_found_again() {
        let (mut host, mut scene) = mounted(&format!(
            r#"[["c",1,"RCTView",{{}}],["c",3,"RCTScrollView",{{"height":100}}],["c",4,"RCTView",{{}}],
            ["c",5,"RCTView",{{"height":0}}],["c",6,"RCTView",{{"height":2000}}],{},
            ["c",2,"RCTView",{{"height":300}}],["k",3,[4]],["k",2,[3]],["k",1,[2]],["r",1]]"#,
            rows(0, 6)
        ));
        scene.pick(0.0, 30.0, Unit::Character);
        assert!(scene.pick_to(200.0, 300.0, Unit::Character));
        assert_eq!(scene.picked_in(), Some(3));
        assert_eq!(scene.picked_text().unwrap(), "Row 1\nRow 2\nRow 3\nRow 4");
        // Under the list, its rows out of sight are not there.
        scene.pick(0.0, 105.0, Unit::Character);
        scene.pick_to(200.0, 85.0, Unit::Character);
        assert_eq!(scene.picked_in(), None);
        assert!(!scene.has_picked());
        scene.pick(0.0, 30.0, Unit::Character);
        scene.pick_to(200.0, 300.0, Unit::Character);
        assert!(scene.drag_scroll(3, 60.0));
        commit(&mut host, &mut scene, &format!("[{}]", rows(3, 9)));
        assert!(scene.pick_to(200.0, 300.0, Unit::Character));
        let all = "Row 1\nRow 2\nRow 3\nRow 4\nRow 5\nRow 6\nRow 7";
        assert_eq!(scene.picked_text().unwrap(), all);
        // Far away, then back: still there to copy, and shown again.
        scene.scroll_to(3, 800.0, false);
        commit(&mut host, &mut scene, &format!("[{}]", rows(40, 46)));
        assert_eq!(scene.picked_text().unwrap(), all);
        assert!((40..46).all(|row| scene.picked_of(100 + row * 2).is_none()));
        scene.scroll_to(3, 0.0, false);
        commit(&mut host, &mut scene, &format!("[{}]", rows(0, 6)));
        assert!(scene.picked_of(100).is_none());
        assert!((1..6).all(|row| scene.picked_of(100 + row * 2).is_some()));
        assert_eq!(scene.picked_text().unwrap(), all);
        // Its scroll view goes, and it with it.
        commit(&mut host, &mut scene, r#"[["k",1,[]]]"#);
        assert!(!scene.has_picked());
    }
}
