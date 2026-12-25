//! How a view is finished (orbit's `src/finish.ts`): its own corners, turn and
//! scale, and how its changes play. The window's thread plays them, so they
//! are smooth whatever JS is doing.

use serde_json::Value;
use vello::kurbo::{CubicBez, ParamCurve as _};

use crate::scene::{Effects, Look, View};
use std::collections::HashMap;

/// What a transition plays: `src/finish.ts`'s sum.
const COLORS: u64 = 1;
const OPACITY: u64 = 2;
const TRANSLATE: u64 = 4;
const SHADOW: u64 = 8;
const SCALE: u64 = 16;
const TURN: u64 = 32;

/// Dp, and percents of the view's own size: x, then y.
type Shift = [f32; 4];

fn moved(shift: Shift, size: [f32; 2]) -> [f32; 2] {
    let [x, of_width, y, of_height] = shift;
    [
        x + size[0] * of_width / 100.0,
        y + size[1] * of_height / 100.0,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// In seconds.
    lasts: f64,
    delay: f64,
    ease: [f64; 4],
}

impl Timing {
    fn read(from: &Value) -> Option<Timing> {
        let seconds = |key: &str| from[key].as_f64().map(|ms| ms / 1e3);
        Some(Timing {
            lasts: seconds("ms").filter(|s| *s > 0.0)?,
            delay: seconds("delay").unwrap_or(0.0),
            ease: numbers(&from["ease"])?.map(f64::from),
        })
    }

    /// How far it is, once eased, after `elapsed` seconds.
    fn at(&self, elapsed: f64) -> f64 {
        self.eased(((elapsed - self.delay) / self.lasts).clamp(0.0, 1.0))
    }

    fn eased(&self, x: f64) -> f64 {
        let [x1, y1, x2, y2] = self.ease;
        if (x1, x2) == (y1, y2) || x <= 0.0 || x >= 1.0 {
            return x;
        }
        // x grows with the curve's parameter: halved until it is found.
        let curve = CubicBez::new((0.0, 0.0), (x1, y1), (x2, y2), (1.0, 1.0));
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            if curve.eval(middle).x < x {
                low = middle;
            } else {
                high = middle;
            }
        }
        curve.eval((low + high) / 2.0).y
    }

    fn over(&self, elapsed: f64) -> bool {
        elapsed >= self.delay + self.lasts
    }
}

fn numbers<const N: usize>(from: &Value) -> Option<[f32; N]> {
    let list = from.as_array()?;
    let mut out = [0.0; N];
    for (slot, value) in out.iter_mut().zip(list) {
        *slot = value.as_f64()? as f32;
    }
    (list.len() == N).then_some(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Keyframes {
    /// From what it says to what the view is, or the other way round.
    Enter,
    Exit,
    Spin,
    Pulse,
    Ping,
    Bounce,
    /// A section opens or closes: see `Slide`.
    Open,
    Shut,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Animation {
    name: Keyframes,
    timing: Timing,
    /// `None`: for ever.
    count: Option<f64>,
    opacity: f32,
    scale: f32,
    shift: Shift,
}

impl Animation {
    fn read(from: &Value) -> Option<Animation> {
        Some(Animation {
            name: match from["name"].as_str()? {
                "enter" => Keyframes::Enter,
                "exit" => Keyframes::Exit,
                "spin" => Keyframes::Spin,
                "pulse" => Keyframes::Pulse,
                "ping" => Keyframes::Ping,
                "bounce" => Keyframes::Bounce,
                "accordion-down" => Keyframes::Open,
                "accordion-up" => Keyframes::Shut,
                _ => return None,
            },
            timing: Timing::read(from)?,
            count: from["count"].as_f64().filter(|count| *count > 0.0),
            opacity: from["opacity"].as_f64().unwrap_or(1.0) as f32,
            scale: from["scale"].as_f64().unwrap_or(1.0) as f32,
            shift: numbers(&from["shift"]).unwrap_or_default(),
        })
    }

    fn over(&self, elapsed: f64) -> bool {
        self.count
            .is_some_and(|count| elapsed >= self.timing.delay + self.timing.lasts * count)
    }

    /// What it adds to a view of `size`, after `elapsed` seconds.
    fn pose(&self, elapsed: f64, size: [f32; 2]) -> Pose {
        if self.over(elapsed) && self.name != Keyframes::Exit {
            return Pose::default();
        }
        let turns = ((elapsed - self.timing.delay) / self.timing.lasts).max(0.0);
        // An exit holds its last frame: what plays it is about to go.
        let along = if self.over(elapsed) {
            1.0
        } else {
            turns.fract()
        };
        let eased = self.timing.eased(along) as f32;
        // There and back, each way eased.
        let half = self.timing.eased(1.0 - (along * 2.0 - 1.0).abs()) as f32;
        let still = Pose::default();
        let away = |much: f32| {
            let [x, y] = moved(self.shift, size);
            Pose {
                opacity: mix(1.0, self.opacity, much),
                shift: [x * much, y * much],
                scale: mix(1.0, self.scale, much),
                turn: 0.0,
            }
        };
        match self.name {
            Keyframes::Enter => away(1.0 - eased),
            Keyframes::Exit => away(eased),
            Keyframes::Spin => Pose {
                turn: 360.0 * eased,
                ..still
            },
            Keyframes::Pulse => Pose {
                opacity: 1.0 - half / 2.0,
                ..still
            },
            Keyframes::Ping => Pose {
                opacity: 1.0 - eased,
                scale: 1.0 + eased,
                ..still
            },
            Keyframes::Bounce => Pose {
                shift: [0.0, size[1] * (half - 1.0) / 4.0],
                ..still
            },
            Keyframes::Open | Keyframes::Shut => still,
        }
    }
}

/// Over what a view is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    opacity: f32,
    shift: [f32; 2],
    scale: f32,
    turn: f32,
}

impl Default for Pose {
    fn default() -> Pose {
        Pose {
            opacity: 1.0,
            shift: [0.0; 2],
            scale: 1.0,
            turn: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    /// Top left, top right, bottom right, bottom left.
    pub corners: Option<[f32; 4]>,
    /// The borders' widths, from the top, clockwise, when not all alike.
    pub edges: Option<[f32; 4]>,
    transition: Option<(u64, Timing)>,
    /// The part of the frame's place that is a `translate`.
    shift: Shift,
    scale: f32,
    turn: f32,
    animation: Option<Animation>,
}

impl Finish {
    /// Of a section that opens or closes: how, and whether it opens.
    pub fn section(&self) -> Option<(Timing, bool)> {
        let animation = self.animation?;
        let opens = match animation.name {
            Keyframes::Open => true,
            Keyframes::Shut => false,
            _ => return None,
        };
        Some((animation.timing, opens))
    }

    pub fn read(from: &Value) -> Finish {
        let transition = &from["transition"];
        Finish {
            corners: numbers(&from["corners"]),
            edges: numbers(&from["edges"]),
            transition: transition["what"].as_u64().zip(Timing::read(transition)),
            shift: numbers(&from["shift"]).unwrap_or_default(),
            scale: from["scale"].as_f64().unwrap_or(1.0) as f32,
            turn: from["turn"].as_f64().unwrap_or(0.0) as f32,
            animation: Animation::read(&from["animation"]),
        }
    }
}

/// How a view shows at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub look: Look,
    pub shadow: [f32; 4],
    pub shadow_color: u32,
    /// Its place's, from its frame's.
    pub shift: [f32; 2],
    pub scale: f32,
    /// In degrees.
    pub turn: f32,
}

impl Shown {
    pub fn plain(look: Look, effects: Effects) -> Shown {
        Shown {
            look,
            shadow: effects.shadow,
            shadow_color: effects.shadow_color,
            shift: [0.0; 2],
            scale: 1.0,
            turn: 0.0,
        }
    }
}

fn mix(from: f32, to: f32, much: f32) -> f32 {
    from + (to - from) * much
}

/// Through what they look like: a clear colour has no hue to pass by.
fn mix_colors(from: u32, to: u32, much: f32) -> u32 {
    if from == to {
        return to;
    }
    let (from, to) = (from.to_be_bytes(), to.to_be_bytes());
    let alpha = mix(f32::from(from[0]), f32::from(to[0]), much);
    let mut out = [alpha.round() as u8; 4];
    for i in 1..4 {
        let weighed = |color: [u8; 4]| f32::from(color[i]) * f32::from(color[0]);
        let channel = mix(weighed(from), weighed(to), much);
        out[i] = if alpha > 0.0 {
            (channel / alpha).round() as u8
        } else {
            0
        };
    }
    u32::from_be_bytes(out)
}

/// A view's transition and animation, as they play.
pub struct Playing {
    finish: Finish,
    /// What the commits have made of it.
    target: Shown,
    from: Shown,
    now: Shown,
    /// When each began: `None` until its first frame.
    changed: Option<Option<f64>>,
    entered: Option<Option<f64>>,
    pose: Pose,
    size: [f32; 2],
    /// The last frame it was painted in.
    pub painted: u64,
}

impl Playing {
    pub fn new(finish: Finish, plain: Shown, size: [f32; 2]) -> Playing {
        let mut playing = Playing {
            finish,
            target: plain,
            from: plain,
            now: plain,
            changed: None,
            entered: finish.animation.map(|_| None),
            pose: Pose::default(),
            size,
            painted: 0,
        };
        playing.target = playing.committed(plain);
        playing.now = playing.target;
        playing.pose = playing.posed(0.0);
        playing
    }

    fn committed(&self, plain: Shown) -> Shown {
        Shown {
            shift: moved(self.finish.shift, self.size),
            scale: self.finish.scale,
            turn: self.finish.turn,
            ..plain
        }
    }

    fn posed(&self, elapsed: f64) -> Pose {
        self.finish
            .animation
            .filter(|_| self.entered.is_some())
            .map_or_else(Pose::default, |a| a.pose(elapsed, self.size))
    }

    /// A commit changed the view.
    pub fn change(&mut self, finish: Finish, plain: Shown, size: [f32; 2]) {
        let before = std::mem::replace(&mut self.finish, finish);
        self.size = size;
        if before.animation != finish.animation {
            self.entered = finish.animation.map(|_| None);
            self.pose = self.posed(0.0);
        }
        let old = self.target;
        self.target = self.committed(plain);
        let to = self.target;
        let what = finish.transition.map_or(0, |(what, _)| what);
        let changed = |bit: u64, differs: bool| what & bit != 0 && differs;
        // A percentage of a new size is not a new `translate`.
        if changed(TRANSLATE, before.shift != finish.shift)
            || changed(OPACITY, old.look.opacity != to.look.opacity)
            || changed(SCALE, old.scale != to.scale)
            || changed(TURN, old.turn != to.turn)
            || changed(
                SHADOW,
                (old.shadow, old.shadow_color) != (to.shadow, to.shadow_color),
            )
            || changed(
                COLORS,
                (old.look.background, old.look.border_color)
                    != (to.look.background, to.look.border_color),
            )
        {
            self.from = self.now;
            self.changed = Some(None);
        }
        self.step(0.0);
    }

    /// What shows when the transition is at `much`.
    fn step(&mut self, much: f32) {
        let (from, to) = (self.from, self.target);
        let what = match (self.changed, self.finish.transition) {
            (Some(_), Some((what, _))) => what,
            _ => 0,
        };
        let on = |bit: u64| if what & bit != 0 { much } else { 1.0 };
        let paint = |from: u32, to: u32, bit: u64| mix_colors(from, to, on(bit));
        self.now = Shown {
            look: Look {
                background: paint(from.look.background, to.look.background, COLORS),
                border_color: paint(from.look.border_color, to.look.border_color, COLORS),
                opacity: mix(from.look.opacity, to.look.opacity, on(OPACITY)),
                ..to.look
            },
            shadow: std::array::from_fn(|i| mix(from.shadow[i], to.shadow[i], on(SHADOW))),
            shadow_color: paint(from.shadow_color, to.shadow_color, SHADOW),
            shift: std::array::from_fn(|i| mix(from.shift[i], to.shift[i], on(TRANSLATE))),
            scale: mix(from.scale, to.scale, on(SCALE)),
            turn: mix(from.turn, to.turn, on(TURN)),
        };
    }

    /// One frame, `now` seconds from the app's start.
    pub fn tick(&mut self, now: f64) {
        if let Some(began) = &mut self.changed {
            let elapsed = now - *began.get_or_insert(now);
            match self.finish.transition {
                Some((_, timing)) if !timing.over(elapsed) => self.step(timing.at(elapsed) as f32),
                _ => {
                    self.changed = None;
                    self.step(1.0);
                }
            }
        }
        if let (Some(began), Some(animation)) = (&mut self.entered, self.finish.animation) {
            let elapsed = now - *began.get_or_insert(now);
            self.pose = animation.pose(elapsed, self.size);
            if animation.over(elapsed) {
                self.entered = None;
            }
        }
    }

    /// Whether another frame would differ. One that never ends only counts
    /// when the frame `painted` had it on screen.
    pub fn moves(&self, painted: u64) -> bool {
        let endless = self.finish.animation.is_some_and(|a| a.count.is_none());
        self.changed.is_some() || (self.entered.is_some() && (!endless || self.painted == painted))
    }

    /// How the view shows, its place told from its frame's.
    pub fn shown(&self) -> Shown {
        let (now, pose) = (self.now, self.pose);
        Shown {
            look: Look {
                opacity: now.look.opacity * pose.opacity,
                ..now.look
            },
            shift: std::array::from_fn(|i| now.shift[i] - self.target.shift[i] + pose.shift[i]),
            scale: now.scale * pose.scale,
            turn: now.turn + pose.turn,
            ..now
        }
    }

    pub fn corners(&self) -> Option<[f32; 4]> {
        self.finish.corners
    }

    pub fn edges(&self) -> Option<[f32; 4]> {
        self.finish.edges
    }
}

/// A frame's top, left and height: a width would lay its texts out again.
fn slid(from: [f32; 4], to: [f32; 4], much: f32) -> [f32; 4] {
    let at = |i: usize| mix(from[i], to[i], much);
    [at(0), at(1), to[2], at(3)]
}

/// A section opens or closes: the commit laid out how it ends, and what that
/// moved gets there together, as if each frame had been laid out.
pub struct Slide {
    timing: Timing,
    /// `None` until its first frame.
    began: Option<f64>,
    much: f32,
    late: bool,
    moved: HashMap<i32, ([f32; 4], [f32; 4])>,
}

/// How long the commits that follow from the first may still join it.
const JOINED: f64 = 0.05;

impl Slide {
    /// `before` has a slide under way start again from where it is.
    pub fn new(timing: Timing, before: Option<Slide>, views: &HashMap<i32, View>) -> Slide {
        let mut moved = before.map(|slide| slide.moved).unwrap_or_default();
        moved.retain(|tag, (from, _)| views.get(tag).map(|view| *from = view.frame).is_some());
        Slide {
            timing,
            began: None,
            much: 0.0,
            late: false,
            moved,
        }
    }

    /// A commit took a view from `now`, where it showed, to `to`. Whether it
    /// slides there.
    pub fn take(&mut self, tag: i32, now: [f32; 4], to: [f32; 4]) -> bool {
        if self.late && !self.moved.contains_key(&tag) {
            return false;
        }
        // Where it would have come from, to show at `now` this far.
        let left = (1.0 - self.much).max(0.01);
        let from = std::array::from_fn(|i| (now[i] - to[i] * self.much) / left);
        self.moved.insert(tag, (from, to));
        true
    }

    /// One frame; false once it is over.
    pub fn tick(&mut self, now: f64, views: &mut HashMap<i32, View>) -> bool {
        let elapsed = now - *self.began.get_or_insert(now);
        let over = self.timing.over(elapsed);
        self.much = self.timing.at(elapsed) as f32;
        self.late = elapsed > JOINED;
        for (tag, (from, to)) in &self.moved {
            if let Some(view) = views.get_mut(tag) {
                view.frame = if over {
                    *to
                } else {
                    slid(*from, *to, self.much)
                };
            }
        }
        !over
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const RED: u32 = 0xffff_0000;
    const BLUE: u32 = 0xff00_00ff;

    fn plain(background: u32, opacity: f32) -> Shown {
        let look = Look {
            background,
            opacity,
            ..Look::default()
        };
        Shown::plain(look, Effects::default())
    }

    fn finish(json: Value) -> Finish {
        Finish::read(&json)
    }

    #[test]
    fn a_covered_change_plays_and_another_jumps() {
        let linear =
            json!({"transition": {"what": 1, "ms": 100, "delay": 0, "ease": [0, 0, 1, 1]}});
        let finish = finish(linear);
        let mut playing = Playing::new(finish, plain(RED, 1.0), [10.0, 10.0]);
        assert!(!playing.moves(0), "the first look is not a change");
        playing.change(finish, plain(BLUE, 0.5), [10.0, 10.0]);
        assert_eq!(playing.shown().look.background, RED);
        assert_eq!(playing.shown().look.opacity, 0.5);
        playing.tick(7.0);
        playing.tick(7.05);
        assert_eq!(playing.shown().look.background, 0xff80_0080);
        // Changed its mind half way: it leaves from there.
        playing.change(finish, plain(RED, 0.5), [10.0, 10.0]);
        assert_eq!(playing.shown().look.background, 0xff80_0080);
        playing.tick(8.0);
        assert!(playing.moves(0));
        playing.tick(8.2);
        assert_eq!(playing.shown().look.background, RED);
        assert!(!playing.moves(0));
    }

    #[test]
    fn a_translate_slides_and_a_new_size_does_not() {
        let at = |percent: u8| {
            finish(json!({
                "transition": {"what": 4, "ms": 100, "delay": 0, "ease": [0, 0, 1, 1]},
                "shift": [0, percent, 0, 0],
            }))
        };
        let mut playing = Playing::new(at(0), plain(RED, 1.0), [20.0, 10.0]);
        playing.change(at(100), plain(RED, 1.0), [20.0, 10.0]);
        // The frame is there already: it shows back where it was.
        assert_eq!(playing.shown().shift, [-20.0, 0.0]);
        playing.tick(1.0);
        playing.tick(1.025);
        assert!((playing.shown().shift[0] + 15.0).abs() < 0.01);
        playing.tick(1.2);
        playing.change(at(100), plain(RED, 1.0), [40.0, 10.0]);
        assert_eq!(playing.shown().shift, [0.0, 0.0]);
        assert!(!playing.moves(0));
    }

    #[test]
    fn a_view_enters_once_and_spins_while_it_shows() {
        let timing = json!([0.25, 0.1, 0.25, 1.0]);
        let enter = finish(json!({"animation": {"name": "enter", "ms": 100, "delay": 0,
            "ease": timing, "count": 1, "opacity": 0, "scale": 0.5, "shift": [0, 0, -8, 0]}}));
        let mut playing = Playing::new(enter, plain(RED, 1.0), [10.0, 10.0]);
        let first = playing.shown();
        assert_eq!((first.look.opacity, first.scale), (0.0, 0.5));
        assert_eq!(first.shift, [0.0, -8.0]);
        playing.tick(1.0);
        playing.tick(1.05);
        let half = playing.shown().look.opacity;
        assert!(
            half > 0.75 && half < 0.85,
            "`ease` is quick at first: {half}"
        );
        playing.tick(1.2);
        assert_eq!(playing.shown(), plain(RED, 1.0));
        assert!(!playing.moves(0));

        let exit = finish(json!({"animation": {"name": "exit", "ms": 100, "delay": 0,
            "ease": timing, "count": 1, "opacity": 0, "scale": 0.5, "shift": [0, 0, 8, 0]}}));
        playing.change(exit, plain(RED, 1.0), [10.0, 10.0]);
        assert_eq!(playing.shown(), plain(RED, 1.0));
        playing.tick(2.0);
        playing.tick(2.2);
        let last = playing.shown();
        assert_eq!((last.look.opacity, last.scale), (0.0, 0.5));
        assert!(!playing.moves(0), "it holds its last frame");
        playing.change(exit, plain(BLUE, 1.0), [10.0, 10.0]);
        assert_eq!(playing.shown().look.opacity, 0.0);

        let spin = finish(json!({"animation": {"name": "spin", "ms": 1000, "delay": 0,
            "ease": [0, 0, 1, 1], "count": 0}}));
        let mut playing = Playing::new(spin, plain(RED, 1.0), [10.0, 10.0]);
        playing.tick(5.0);
        playing.tick(7.25);
        assert_eq!(playing.shown().turn, 90.0);
        playing.painted = 3;
        assert!(playing.moves(3));
        assert!(!playing.moves(4), "scrolled away, it costs nothing");
    }

    #[test]
    fn clear_has_no_hue() {
        assert_eq!(mix_colors(0, RED, 0.5), 0x80ff_0000);
    }
}
