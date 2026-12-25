//! Press, long press, pan and swipe, recognized on the UI thread.
//!
//! The platform hands every touch to `touch` as it arrives, and calls `tick`
//! on every vsync; nothing waits for JS. What comes back is a list of
//! commands: the press feedback to show now (a ripple, on the UI thread), the
//! gesture a view claimed (the platform then stops feeding the scroll view
//! under it), and the events to deliver to JS when it can take them.
//!
//! The commit (JS thread) keeps the tree this needs: each mounted node's
//! parent, the gestures its handlers asked for, and whether it scrolls.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// Gesture flags a node's handlers ask for (its `gestures` prop).
pub const PRESS: u8 = 1;
pub const LONG_PRESS: u8 = 2;
pub const PAN: u8 = 4;
pub const SWIPE: u8 = 8;

/// Touch actions from the platform.
pub const DOWN: u8 = 0;
pub const MOVE: u8 = 1;
pub const UP: u8 = 2;
pub const CANCEL: u8 = 3;

/// Show or hide the press feedback: i32 tag, u8 on, f32 x, f32 y (the touch, dp, root).
pub const CMD_PRESSED: u8 = 1;
/// A view claimed the gesture: i32 tag. The scroll view under it stops.
pub const CMD_CLAIM: u8 = 2;
/// An event for JS: i32 tag, then the type and its JSON data, each i32 length + UTF-8.
pub const CMD_EVENT: u8 = 3;
/// A recognized press asks for a haptic feedback, before its event: i32 tag,
/// u8 kind (the node's `haptic` prop, a code of OrbitHaptic.kt).
pub const CMD_HAPTIC: u8 = 4;

/// How far a finger moves (dp) before a press becomes a drag.
const SLOP: f32 = 10.0;
/// How long a press is held before it is a long press.
const LONG_PRESS_NS: i64 = 500_000_000;
/// Inside a scroll view the feedback waits this long, so a scroll that starts
/// on a row does not flash it (Android's tap timeout).
const FEEDBACK_DELAY_NS: i64 = 100_000_000;
/// The speed (dp/s) a pan must end with to be a swipe.
const SWIPE_SPEED: f32 = 500.0;
/// The span of recent moves the release velocity is taken over.
const VELOCITY_WINDOW_NS: i64 = 100_000_000;

struct NodeInfo {
    parent: i32,
    flags: u8,
    /// The haptic feedback a press gives, 0 for none.
    haptic: u8,
    scroll: bool,
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum State {
    /// Down, not moved past the slop: a press or a long press to be.
    Pending,
    /// Held long enough: the long press fired, the release does nothing more.
    LongPressed,
    /// Moved past the slop and claimed by a pan or a swipe.
    Panning,
}

/// Who hears each kind of gesture of a touch: the nearest node at or above
/// it that asked for that kind, so a row's press leaves a swipe to the screen
/// around it, as events that bubble do in a browser.
#[derive(Clone, Copy, Default)]
struct Owners {
    /// The nearest node with a press or a long press, and its flags: one
    /// node, so that holding a button does not long press the card around it.
    tap: Option<(i32, u8)>,
    pan: Option<i32>,
    swipe: Option<i32>,
}

impl Owners {
    fn is_empty(&self) -> bool {
        self.tap.is_none() && self.pan.is_none() && self.swipe.is_none()
    }

    fn tap_for(&self, kind: u8) -> Option<i32> {
        self.tap.filter(|(_, flags)| flags & kind != 0).map(|t| t.0)
    }

    fn forget(&mut self, tag: i32) {
        self.tap = self.tap.filter(|t| t.0 != tag);
        self.pan = self.pan.filter(|t| *t != tag);
        self.swipe = self.swipe.filter(|t| *t != tag);
    }
}

struct Active {
    owners: Owners,
    in_scroll: bool,
    start: (f32, f32, i64),
    samples: VecDeque<(i64, f32, f32)>,
    state: State,
    feedback_shown: bool,
}

impl Active {
    /// Add a sample, keeping only the last `VELOCITY_WINDOW_NS` of them (at
    /// least two): the velocity is taken over what is left.
    fn sample(&mut self, now: i64, x: f32, y: f32) {
        self.samples.push_back((now, x, y));
        while self.samples.len() > 2
            && self
                .samples
                .front()
                .is_some_and(|(t, _, _)| now - t > VELOCITY_WINDOW_NS)
        {
            self.samples.pop_front();
        }
    }
}

#[derive(Default)]
pub struct Gestures {
    nodes: HashMap<i32, NodeInfo>,
    active: Option<Active>,
    /// The pointer is a mouse: dragging it scrolls nothing, so a pan has no
    /// scroll view to leave it to.
    pub mouse: bool,
}

pub static GESTURES: Mutex<Option<Gestures>> = Mutex::new(None);

pub fn with<R>(f: impl FnOnce(&mut Gestures) -> R) -> R {
    let mut guard = GESTURES.lock().unwrap_or_else(|p| p.into_inner());
    f(guard.get_or_insert_with(Gestures::default))
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_str(out: &mut Vec<u8>, s: &str) {
    put_i32(out, s.len() as i32);
    out.extend_from_slice(s.as_bytes());
}

fn feedback(out: &mut Vec<u8>, tag: i32, on: bool, x: f32, y: f32) {
    out.push(CMD_PRESSED);
    put_i32(out, tag);
    out.push(u8::from(on));
    put_f32(out, x);
    put_f32(out, y);
}

fn event(out: &mut Vec<u8>, tag: i32, kind: &str, data: &serde_json::Value) {
    out.push(CMD_EVENT);
    put_i32(out, tag);
    put_str(out, kind);
    put_str(out, &data.to_string());
}

impl Gestures {
    // ---- the tree, kept by the commit

    pub fn set_node(&mut self, tag: i32, flags: u8, scroll: bool) {
        let entry = self.nodes.entry(tag).or_insert(NodeInfo {
            parent: 0,
            flags: 0,
            haptic: 0,
            scroll: false,
        });
        entry.flags = flags;
        entry.scroll = scroll;
    }

    pub fn set_haptic(&mut self, tag: i32, haptic: u8) {
        if let Some(node) = self.nodes.get_mut(&tag) {
            node.haptic = haptic;
        }
    }

    pub fn set_parent(&mut self, tag: i32, parent: i32) {
        if let Some(node) = self.nodes.get_mut(&tag) {
            node.parent = parent;
        }
    }

    pub fn remove(&mut self, tag: i32) {
        self.nodes.remove(&tag);
        if let Some(active) = self.active.as_mut() {
            active.owners.forget(tag);
            if active.owners.is_empty() {
                self.active = None;
            }
        }
    }

    /// Who hears a touch on `hit`, and whether it is in a scroll view: one
    /// above the owner, or between the owner and the touch.
    fn owners_of(&self, hit: i32) -> (Owners, bool) {
        let mut owners = Owners::default();
        let mut in_scroll = false;
        let mut tag = hit;
        // The depth bound stops a cycle a bad tree would make.
        for _ in 0..10_000 {
            let Some(info) = self.nodes.get(&tag) else {
                break;
            };
            let taps = info.flags & (PRESS | LONG_PRESS);
            if taps != 0 {
                owners.tap = owners.tap.or(Some((tag, taps)));
            }
            if info.flags & PAN != 0 {
                owners.pan = owners.pan.or(Some(tag));
            }
            if info.flags & SWIPE != 0 {
                owners.swipe = owners.swipe.or(Some(tag));
            }
            in_scroll |= info.scroll;
            if info.parent == 0 {
                break;
            }
            tag = info.parent;
        }
        (owners, in_scroll)
    }

    /// The gestures heard at `hit`, by it or the nodes above it, each kind by
    /// its own owner: their flags, 0 for none.
    pub fn asked_at(&self, hit: i32) -> u8 {
        let (owners, _) = self.owners_of(hit);
        owners.tap.map_or(0, |(_, taps)| taps)
            | if owners.pan.is_some() { PAN } else { 0 }
            | if owners.swipe.is_some() { SWIPE } else { 0 }
    }

    // ---- recognition

    /// A touch (dp, the root's coordinates). `hit` is the deepest view under a
    /// DOWN; ignored otherwise.
    pub fn touch(&mut self, action: u8, x: f32, y: f32, now: i64, hit: i32, out: &mut Vec<u8>) {
        match action {
            DOWN => {
                self.end(out, x, y);
                let (owners, in_scroll) = self.owners_of(hit);
                if owners.is_empty() {
                    return;
                }
                let mut active = Active {
                    owners,
                    in_scroll,
                    start: (x, y, now),
                    samples: VecDeque::from([(now, x, y)]),
                    state: State::Pending,
                    feedback_shown: false,
                };
                if let Some((tag, _)) = owners.tap.filter(|_| !in_scroll) {
                    feedback(out, tag, true, x, y);
                    active.feedback_shown = true;
                }
                self.active = Some(active);
            }
            MOVE => self.moved(x, y, now, out),
            UP => self.released(x, y, now, out),
            _ => self.end(out, x, y),
        }
    }

    /// Every vsync: a long press held long enough, a delayed feedback due.
    pub fn tick(&mut self, now: i64, out: &mut Vec<u8>) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        if active.state != State::Pending {
            return;
        }
        let (x, y, start) = active.start;
        let Some((tag, _)) = active.owners.tap else {
            return;
        };
        if !active.feedback_shown && now - start >= FEEDBACK_DELAY_NS {
            feedback(out, tag, true, x, y);
            active.feedback_shown = true;
        }
        if active.owners.tap_for(LONG_PRESS).is_some() && now - start >= LONG_PRESS_NS {
            active.state = State::LongPressed;
            event(
                out,
                tag,
                "topLongPress",
                &serde_json::json!({ "pageX": x, "pageY": y }),
            );
        }
    }

    fn moved(&mut self, x: f32, y: f32, now: i64, out: &mut Vec<u8>) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let scrolls = active.in_scroll && !self.mouse;
        active.sample(now, x, y);
        let (sx, sy, _) = active.start;
        let (dx, dy) = (x - sx, y - sy);
        let pan = active.owners.pan;
        match active.state {
            State::Pending if dx.hypot(dy) > SLOP => {
                // Along a scroll view's axis, the scroll view wins; across
                // it, or outside one, a pan or a swipe claims the gesture.
                let claims = !scrolls || dx.abs() > dy.abs();
                let Some(claimer) = pan.or(active.owners.swipe).filter(|_| claims) else {
                    self.end(out, x, y);
                    return;
                };
                if let Some((tag, _)) = active.owners.tap.filter(|_| active.feedback_shown) {
                    feedback(out, tag, false, x, y);
                }
                active.feedback_shown = false;
                active.state = State::Panning;
                out.push(CMD_CLAIM);
                put_i32(out, claimer);
                if let Some(tag) = pan {
                    event(
                        out,
                        tag,
                        "topPan",
                        &pan_data("start", (sx, sy), dx, dy, 0.0, 0.0),
                    );
                }
            }
            State::Panning => {
                if let Some(tag) = pan {
                    let (vx, vy) = velocity(&active.samples);
                    event(
                        out,
                        tag,
                        "topPan",
                        &pan_data("move", (x, y), dx, dy, vx, vy),
                    );
                }
            }
            _ => {}
        }
    }

    fn released(&mut self, x: f32, y: f32, now: i64, out: &mut Vec<u8>) {
        let Some(mut active) = self.active.take() else {
            return;
        };
        active.sample(now, x, y);
        let (sx, sy, _) = active.start;
        let (dx, dy) = (x - sx, y - sy);
        match active.state {
            State::Pending => {
                let Some((tag, _)) = active.owners.tap else {
                    return;
                };
                // A tap shorter than the feedback delay still flashes it.
                if !active.feedback_shown {
                    feedback(out, tag, true, sx, sy);
                }
                feedback(out, tag, false, x, y);
                if active.owners.tap_for(PRESS).is_some() {
                    let haptic = self.nodes.get(&tag).map_or(0, |n| n.haptic);
                    if haptic != 0 {
                        out.push(CMD_HAPTIC);
                        put_i32(out, tag);
                        out.push(haptic);
                    }
                    event(
                        out,
                        tag,
                        "topPress",
                        &serde_json::json!({ "pageX": x, "pageY": y }),
                    );
                }
            }
            State::LongPressed => {
                if let Some((tag, _)) = active.owners.tap {
                    feedback(out, tag, false, x, y);
                }
            }
            State::Panning => {
                let (vx, vy) = velocity(&active.samples);
                if let Some(tag) = active.owners.pan {
                    event(out, tag, "topPan", &pan_data("end", (x, y), dx, dy, vx, vy));
                }
                if let Some(tag) = active.owners.swipe {
                    let horizontal = vx.abs() >= vy.abs();
                    let speed = if horizontal { vx.abs() } else { vy.abs() };
                    if speed >= SWIPE_SPEED {
                        let direction = match (horizontal, vx > 0.0, vy > 0.0) {
                            (true, true, _) => "right",
                            (true, false, _) => "left",
                            (false, _, true) => "down",
                            (false, _, false) => "up",
                        };
                        event(
                            out,
                            tag,
                            "topSwipe",
                            &serde_json::json!({
                                "direction": direction,
                                "pageX": x,
                                "pageY": y,
                                "vx": vx,
                                "vy": vy,
                            }),
                        );
                    }
                }
            }
        }
    }

    /// Drop the gesture in progress: its feedback goes, a pan is cancelled.
    fn end(&mut self, out: &mut Vec<u8>, x: f32, y: f32) {
        let Some(active) = self.active.take() else {
            return;
        };
        if let Some((tag, _)) = active.owners.tap.filter(|_| active.feedback_shown) {
            feedback(out, tag, false, x, y);
        }
        if let Some(tag) = active.owners.pan.filter(|_| active.state == State::Panning) {
            let (sx, sy, _) = active.start;
            event(
                out,
                tag,
                "topPan",
                &pan_data("cancel", (x, y), x - sx, y - sy, 0.0, 0.0),
            );
        }
    }
}

/// A pan's event. `page` is where the finger is — on `start`, where it first
/// came down — in the root's dp; the host adds where that is in the view.
fn pan_data(
    phase: &str,
    page: (f32, f32),
    dx: f32,
    dy: f32,
    vx: f32,
    vy: f32,
) -> serde_json::Value {
    serde_json::json!({
        "phase": phase,
        "pageX": page.0,
        "pageY": page.1,
        "dx": dx,
        "dy": dy,
        "vx": vx,
        "vy": vy,
    })
}

/// dp per second over the recent moves.
fn velocity(samples: &VecDeque<(i64, f32, f32)>) -> (f32, f32) {
    let (Some(first), Some(last)) = (samples.front(), samples.back()) else {
        return (0.0, 0.0);
    };
    let dt = (last.0 - first.0) as f32 / 1e9;
    if dt <= 0.0 {
        return (0.0, 0.0);
    }
    ((last.1 - first.1) / dt, (last.2 - first.2) / dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    /// Commands decoded: ("pressed", tag, on) / ("claim", tag) / (type, tag, data).
    fn decode(buf: &[u8]) -> Vec<(String, i32, String)> {
        let i32_at = |i: usize| i32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
        let mut out = Vec::new();
        let mut i = 0;
        while i < buf.len() {
            let tag = i32_at(i + 1);
            match buf[i] {
                CMD_PRESSED => {
                    out.push(("pressed".into(), tag, (buf[i + 5] == 1).to_string()));
                    i += 1 + 4 + 1 + 8;
                }
                CMD_CLAIM => {
                    out.push(("claim".into(), tag, String::new()));
                    i += 5;
                }
                CMD_EVENT => {
                    let mut at = i + 5;
                    let len = i32_at(at) as usize;
                    let kind = String::from_utf8(buf[at + 4..at + 4 + len].to_vec()).unwrap();
                    at += 4 + len;
                    let len = i32_at(at) as usize;
                    let data = String::from_utf8(buf[at + 4..at + 4 + len].to_vec()).unwrap();
                    out.push((kind, tag, data));
                    i = at + 4 + len;
                }
                CMD_HAPTIC => {
                    out.push(("haptic".into(), tag, buf[i + 5].to_string()));
                    i += 6;
                }
                c => panic!("unknown command {c}"),
            }
        }
        out
    }

    /// A row (5) with `flags` holding a text (7), in a column (3), maybe in a scroll view (1).
    fn tree(flags: u8, scroll: bool) -> Gestures {
        let mut g = Gestures::default();
        g.set_node(1, 0, scroll);
        g.set_node(3, 0, false);
        g.set_node(5, flags, false);
        g.set_node(7, 0, false);
        g.set_parent(3, 1);
        g.set_parent(5, 3);
        g.set_parent(7, 5);
        g
    }

    fn run(g: &mut Gestures, steps: &[(u8, f32, f32, i64)]) -> Vec<(String, i32, String)> {
        let mut out = Vec::new();
        for &(action, x, y, t) in steps {
            if action == 9 {
                g.tick(t * MS, &mut out);
            } else {
                g.touch(action, x, y, t * MS, 7, &mut out);
            }
        }
        decode(&out)
    }

    const TICK: u8 = 9;

    fn kinds(cmds: &[(String, i32, String)]) -> Vec<&str> {
        cmds.iter().map(|(k, _, _)| k.as_str()).collect()
    }

    #[test]
    fn a_press_asks_for_its_rows_haptic_before_its_event() {
        let mut g = tree(PRESS, false);
        g.set_haptic(5, 3);
        let cmds = run(&mut g, &[(DOWN, 10.0, 10.0, 0), (UP, 12.0, 11.0, 80)]);
        assert_eq!(
            kinds(&cmds),
            vec!["pressed", "pressed", "haptic", "topPress"]
        );
        assert_eq!(cmds[2], ("haptic".into(), 5, "3".into()));
    }

    #[test]
    fn a_long_press_or_a_scroll_on_a_row_gives_no_press_haptic() {
        let mut g = tree(PRESS | LONG_PRESS, true);
        g.set_haptic(5, 3);
        let held = run(
            &mut g,
            &[
                (DOWN, 0.0, 0.0, 0),
                (TICK, 0.0, 0.0, 600),
                (UP, 0.0, 0.0, 700),
            ],
        );
        assert!(kinds(&held).contains(&"topLongPress"));
        assert!(!kinds(&held).contains(&"haptic"));
        let scrolled = run(
            &mut g,
            &[
                (DOWN, 0.0, 0.0, 0),
                (MOVE, 0.0, 40.0, 50),
                (UP, 0.0, 60.0, 90),
            ],
        );
        assert!(!kinds(&scrolled).contains(&"haptic"));
    }

    #[test]
    fn a_tap_on_a_text_presses_its_pressable_row_with_feedback_at_once() {
        let mut g = tree(PRESS, false);
        let cmds = run(&mut g, &[(DOWN, 10.0, 10.0, 0), (UP, 12.0, 11.0, 80)]);
        assert_eq!(kinds(&cmds), vec!["pressed", "pressed", "topPress"]);
        assert!(cmds.iter().all(|(_, tag, _)| *tag == 5));
        assert_eq!(cmds[0].2, "true");
        assert_eq!(cmds[1].2, "false");
    }

    #[test]
    fn moving_past_the_slop_cancels_a_press() {
        let mut g = tree(PRESS, false);
        let cmds = run(
            &mut g,
            &[
                (DOWN, 10.0, 10.0, 0),
                (MOVE, 10.0, 30.0, 16),
                (UP, 10.0, 30.0, 32),
            ],
        );
        assert_eq!(kinds(&cmds), vec!["pressed", "pressed"]);
    }

    #[test]
    fn in_a_scroll_view_the_feedback_waits_and_a_scroll_never_flashes_it() {
        let mut g = tree(PRESS, true);
        // A scroll starting on the row: no feedback at all, no press.
        let scrolled = run(
            &mut g,
            &[
                (DOWN, 10.0, 10.0, 0),
                (TICK, 0.0, 0.0, 16),
                (MOVE, 10.0, 40.0, 32),
                (UP, 10.0, 90.0, 60),
            ],
        );
        assert!(scrolled.is_empty(), "{scrolled:?}");
        // Held still: the feedback comes after the delay, the press on release.
        let held = run(
            &mut g,
            &[
                (DOWN, 10.0, 10.0, 0),
                (TICK, 0.0, 0.0, 50),
                (TICK, 0.0, 0.0, 110),
                (UP, 10.0, 10.0, 200),
            ],
        );
        assert_eq!(kinds(&held), vec!["pressed", "pressed", "topPress"]);
        // A quick tap still flashes it.
        let quick = run(&mut g, &[(DOWN, 10.0, 10.0, 0), (UP, 10.0, 10.0, 40)]);
        assert_eq!(kinds(&quick), vec!["pressed", "pressed", "topPress"]);
    }

    #[test]
    fn a_long_press_fires_from_the_tick_and_replaces_the_press() {
        let mut g = tree(PRESS | LONG_PRESS, false);
        let cmds = run(
            &mut g,
            &[
                (DOWN, 10.0, 10.0, 0),
                (TICK, 0.0, 0.0, 300),
                (TICK, 0.0, 0.0, 510),
                (UP, 10.0, 10.0, 700),
            ],
        );
        assert_eq!(kinds(&cmds), vec!["pressed", "topLongPress", "pressed"]);
    }

    #[test]
    fn a_horizontal_pan_in_a_scroll_view_claims_and_ends_as_a_swipe() {
        let mut g = tree(PRESS | PAN | SWIPE, true);
        let cmds = run(
            &mut g,
            &[
                (DOWN, 100.0, 10.0, 0),
                (MOVE, 80.0, 12.0, 16),
                (MOVE, 40.0, 14.0, 32),
                (UP, 0.0, 15.0, 48),
            ],
        );
        assert_eq!(
            kinds(&cmds),
            vec!["claim", "topPan", "topPan", "topPan", "topSwipe"]
        );
        assert!(cmds[1].2.contains(r#""phase":"start""#));
        assert!(cmds[3].2.contains(r#""phase":"end""#));
        assert!(cmds[4].2.contains(r#""direction":"left""#), "{}", cmds[4].2);
        assert!(!kinds(&cmds).contains(&"topPress"));
    }

    #[test]
    fn a_mouse_drags_down_in_a_scroll_view_too() {
        let mut g = tree(PAN, true);
        g.mouse = true;
        let cmds = run(
            &mut g,
            &[
                (DOWN, 10.0, 10.0, 0),
                (MOVE, 12.0, 40.0, 16),
                (UP, 12.0, 120.0, 40),
            ],
        );
        assert_eq!(kinds(&cmds), vec!["claim", "topPan", "topPan"]);
    }

    #[test]
    fn a_vertical_drag_on_a_pannable_row_is_left_to_its_scroll_view() {
        let mut g = tree(PRESS | SWIPE, true);
        let cmds = run(
            &mut g,
            &[
                (DOWN, 10.0, 10.0, 0),
                (MOVE, 12.0, 40.0, 16),
                (UP, 12.0, 120.0, 40),
            ],
        );
        assert!(cmds.is_empty(), "{cmds:?}");
    }

    #[test]
    fn a_slow_pan_is_no_swipe_and_a_cancel_ends_the_pan() {
        let mut g = tree(PAN | SWIPE, false);
        let slow = run(
            &mut g,
            &[
                (DOWN, 0.0, 0.0, 0),
                (MOVE, 20.0, 0.0, 200),
                (MOVE, 40.0, 0.0, 400),
                (UP, 41.0, 0.0, 600),
            ],
        );
        assert_eq!(kinds(&slow), vec!["claim", "topPan", "topPan", "topPan"]);
        let cancelled = run(
            &mut g,
            &[
                (DOWN, 0.0, 0.0, 0),
                (MOVE, 30.0, 0.0, 16),
                (CANCEL, 30.0, 0.0, 32),
            ],
        );
        assert_eq!(kinds(&cancelled), vec!["claim", "topPan", "topPan"]);
        assert!(cancelled[2].2.contains(r#""phase":"cancel""#));
    }

    #[test]
    fn the_release_velocity_drops_the_samples_older_than_the_window() {
        // 40 dp in the last 50 ms (800 dp/s), but 40 dp over the whole 110 ms
        // (364 dp/s): the press at 0 ms is out of the window at the release.
        let mut g = tree(PAN | SWIPE, false);
        let cmds = run(
            &mut g,
            &[
                (DOWN, 0.0, 0.0, 0),
                (MOVE, 0.0, 0.0, 60),
                (MOVE, 30.0, 0.0, 100),
                (UP, 40.0, 0.0, 110),
            ],
        );
        assert_eq!(kinds(&cmds), vec!["claim", "topPan", "topPan", "topSwipe"]);
        let end: serde_json::Value = serde_json::from_str(&cmds[2].2).unwrap();
        let vx = end["vx"].as_f64().unwrap();
        assert!((vx - 800.0).abs() < 0.01, "{vx}");
        assert!(
            cmds[3].2.contains(r#""direction":"right""#),
            "{}",
            cmds[3].2
        );
    }

    #[test]
    fn every_event_says_where_the_finger_is_and_a_pan_starts_where_it_came_down() {
        let page = |data: &str| {
            let v: serde_json::Value = serde_json::from_str(data).unwrap();
            (v["pageX"].as_f64().unwrap(), v["pageY"].as_f64().unwrap())
        };
        let mut g = tree(PRESS, false);
        let tap = run(&mut g, &[(DOWN, 10.0, 10.0, 0), (UP, 12.0, 11.0, 80)]);
        assert_eq!(page(&tap[2].2), (12.0, 11.0));

        let mut g = tree(LONG_PRESS, false);
        let held = run(&mut g, &[(DOWN, 30.0, 40.0, 0), (TICK, 0.0, 0.0, 520)]);
        assert_eq!(kinds(&held), vec!["pressed", "topLongPress"]);
        assert_eq!(page(&held[1].2), (30.0, 40.0));

        let mut g = tree(PAN, false);
        let pan = run(
            &mut g,
            &[
                (DOWN, 100.0, 200.0, 0),
                (MOVE, 120.0, 205.0, 16),
                (MOVE, 150.0, 210.0, 32),
                (UP, 160.0, 212.0, 48),
            ],
        );
        assert_eq!(kinds(&pan), vec!["claim", "topPan", "topPan", "topPan"]);
        assert_eq!(page(&pan[1].2), (100.0, 200.0), "start: where it came down");
        assert_eq!(page(&pan[2].2), (150.0, 210.0), "move: where it is now");
        assert_eq!(page(&pan[3].2), (160.0, 212.0));
        assert!(pan[2].2.contains(r#""dx":50.0"#), "{}", pan[2].2);
    }

    #[test]
    fn a_swipe_that_starts_on_a_pressable_reaches_the_parent_that_listens() {
        let swipe = [
            (DOWN, 100.0, 10.0, 0),
            (MOVE, 60.0, 12.0, 16),
            (UP, 0.0, 15.0, 48),
        ];
        let mut g = tree(PRESS, false);
        g.set_node(3, SWIPE, false);
        let cmds = run(&mut g, &swipe);
        assert_eq!(
            kinds(&cmds),
            vec!["pressed", "pressed", "claim", "topSwipe"]
        );
        assert_eq!((cmds[1].1, cmds[3].1), (5, 3));
        // The press still goes to the row, and to it alone.
        let cmds = run(&mut g, &[(DOWN, 10.0, 10.0, 0), (UP, 10.0, 10.0, 40)]);
        assert_eq!(kinds(&cmds), vec!["pressed", "pressed", "topPress"]);
        assert!(cmds.iter().all(|c| c.1 == 5));
        // A pan inside and a swipe outside each hear their own.
        g.set_node(5, PAN, false);
        let cmds = run(&mut g, &swipe);
        assert_eq!(kinds(&cmds), vec!["claim", "topPan", "topPan", "topSwipe"]);
        assert_eq!((cmds[2].1, cmds[3].1), (5, 3));
    }

    #[test]
    fn a_scroll_view_inside_a_swiped_screen_still_scrolls() {
        // Screen (1, swipe) > scroll view (3) > row (5, press) > text (7).
        let mut g = tree(PRESS, false);
        g.set_node(1, SWIPE, false);
        g.set_node(3, 0, true);
        let down = [
            (DOWN, 10.0, 100.0, 0),
            (MOVE, 12.0, 60.0, 16),
            (UP, 12.0, 0.0, 40),
        ];
        assert!(run(&mut g, &down).is_empty());
        let across = [
            (DOWN, 100.0, 10.0, 0),
            (MOVE, 60.0, 12.0, 16),
            (UP, 0.0, 12.0, 40),
        ];
        assert_eq!(kinds(&run(&mut g, &across)), vec!["claim", "topSwipe"]);
    }

    #[test]
    fn a_swipe_outlives_the_pressed_row_it_started_on() {
        let mut g = tree(PRESS, false);
        g.set_node(3, SWIPE, false);
        run(&mut g, &[(DOWN, 100.0, 10.0, 0), (MOVE, 60.0, 10.0, 16)]);
        g.remove(5);
        assert_eq!(
            kinds(&run(&mut g, &[(UP, 0.0, 10.0, 48)])),
            vec!["topSwipe"]
        );
    }

    #[test]
    fn a_touch_outside_any_pressable_does_nothing() {
        let mut g = tree(0, false);
        let cmds = run(&mut g, &[(DOWN, 1.0, 1.0, 0), (UP, 1.0, 1.0, 10)]);
        assert!(cmds.is_empty());
    }
}
