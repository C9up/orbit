//! orbit-host — orbit's native host under aurora.
//!
//! JS (aurora's native renderer) commits a batch of tree operations as JSON:
//!   ["c", tag, viewName, props]   create a node
//!   ["u", tag, props]             merge a props patch
//!   ["k", tag, [childTags]]       replace a node's children
//!   ["r", tag]                    set the root
//! The host keeps the tree, lays it out with taffy (text measured by the
//! platform through a callback), diffs it against what is mounted, and returns
//! a compact binary list of mount operations for the platform layer (Kotlin)
//! to apply to real views. Nodes no longer reachable from the root are dropped
//! and their tags reported back so JS can forget them.
//!
//! A batch the host refuses may have been applied in part; JS then sends what
//! it carried again, so `"c"` on a tag the host holds replaces that node.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::Instant;

pub mod gesture;
pub mod motion;
mod table;
pub mod vector;

use serde_json::{Map, Value};
use taffy::geometry::MinMax;
use taffy::prelude::*;
use taffy::style::GridTemplateRepetition;

/// Measures encoded text (see `encode_text`) under a maximum width, in dp.
/// Returns the width and height as the high and low 32 bits of f32 bit patterns.
pub type MeasureFn = extern "C" fn(spans: *const u8, len: usize, max_width: f32) -> u64;

// Mount operation codes, shared with OrbitHost.kt.
/// How deep views may nest under the root (the root is level 1). taffy lays
/// a tree out by recursing once per level on the caller's stack — React
/// Native's JS thread, about 1 MiB — at about 6 KB a level (x86_64, release):
/// some 170 levels overflow it, and a stack overflow is not a panic
/// `catch_unwind` could stop. Deeper is refused, coded, before any layout.
pub const MAX_DEPTH: usize = 100;

const OP_CREATE: u8 = 1;
const OP_DELETE: u8 = 2;
const OP_CHILDREN: u8 = 3;
const OP_FRAME: u8 = 4;
const OP_VIEW_STYLE: u8 = 5;
const OP_TEXT: u8 = 6;
const OP_ROOT: u8 = 7;
const OP_INPUT: u8 = 8;
const OP_IMAGE: u8 = 9;
const OP_EFFECTS: u8 = 10;
const OP_VECTOR: u8 = 11;
const OP_GRADIENT: u8 = 12;
/// Sent only where JS sends `semantics`: a desktop (src/semantics.ts).
const OP_SEMANTICS: u8 = 13;
/// Likewise (src/finish.ts).
const OP_FINISH: u8 = 14;
/// The runs of a text that are elements of their own, for a host that asked
/// what elements are: JSON, `[[tag, first byte, byte past the last, says], …]`.
const OP_RUNS: u8 = 15;
/// As `OP_FINISH`: `{"z": 10}`, its `z-index` among its siblings.
const OP_STACK: u8 = 16;

const KIND_VIEW: u8 = 0;
const KIND_TEXT: u8 = 1;
const KIND_SCROLL: u8 = 2;
const KIND_INPUT: u8 = 3;
const KIND_IMAGE: u8 = 4;
const KIND_VECTOR: u8 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    View,
    Scroll,
    Text,
    RawText,
    VirtualText,
    /// A native text field: a layout leaf the platform measures by its font.
    TextInput,
    /// An image: a layout leaf sized by its style alone, decoded by the platform.
    Image,
    /// An `<svg>`: a layout leaf sized by its style, drawn from `vector.rs`'s paths.
    Vector,
}

impl Kind {
    fn of(view_name: &str) -> Kind {
        match view_name {
            "RCTText" | "RCTParagraph" => Kind::Text,
            "RCTRawText" => Kind::RawText,
            "RCTVirtualText" => Kind::VirtualText,
            "RCTScrollView" => Kind::Scroll,
            "OrbitTextInput" => Kind::TextInput,
            "OrbitImage" => Kind::Image,
            "OrbitVector" => Kind::Vector,
            _ => Kind::View,
        }
    }
    /// It may be what a touch is on: a view, or an element in a text.
    fn is_touched(self) -> bool {
        self.is_layout() || self == Kind::VirtualText
    }
    fn is_layout(self) -> bool {
        matches!(
            self,
            Kind::View | Kind::Scroll | Kind::Text | Kind::TextInput | Kind::Image | Kind::Vector
        )
    }
}

/// Where `collect_runs` has been: the spans it read (`done`) and those it is
/// inside of (`path`), from the Text down.
struct RunWalk {
    done: HashSet<i32>,
    path: HashSet<i32>,
    /// The bytes read so far, and the elements met: where each starts and ends.
    len: usize,
    elements: Vec<(i32, usize, usize)>,
}

#[derive(Clone, Default, PartialEq, Debug)]
struct TextStyle {
    color: Option<i32>,
    size: Option<f32>,
    /// The CSS font weight, 100..=900.
    weight: Option<u16>,
    italic: Option<bool>,
    /// `run_flags` bits: underlined, struck through.
    decoration: Option<i32>,
    line_height: Option<f32>,
    align: Option<u8>,
    /// The family: one of the app's `@font-face`, or a system one
    /// (`sans-serif`, `serif`, `monospace`).
    family: Option<String>,
    letter_spacing: Option<f32>,
}

impl TextStyle {
    fn over(&self, base: &TextStyle) -> TextStyle {
        TextStyle {
            color: self.color.or(base.color),
            size: self.size.or(base.size),
            weight: self.weight.or(base.weight),
            italic: self.italic.or(base.italic),
            decoration: self.decoration.or(base.decoration),
            line_height: self.line_height.or(base.line_height),
            align: self.align.or(base.align),
            family: self.family.clone().or_else(|| base.family.clone()),
            letter_spacing: self.letter_spacing.or(base.letter_spacing),
        }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
struct Visual {
    background: Option<i32>,
    border_color: Option<i32>,
    /// Top, right, bottom, left, as CSS orders them.
    border: [f32; 4],
    radius: f32,
    opacity: f32,
    gradient: Option<Gradient>,
}

/// A CSS linear gradient, as orbit's style reader writes it (`gradient.ts`):
/// an angle, or a corner whose angle depends on the box, and its stops.
#[derive(Clone, Default, PartialEq, Debug)]
struct Gradient {
    angle: f32,
    corner: (i8, i8),
    stops: Vec<(i32, f32)>,
}

/// More stops than orbit's reader ever writes (32 colours, steps between).
const MAX_GRADIENT_STOPS: usize = 512;

fn gradient(v: &Value) -> Option<Gradient> {
    let mut words = v.as_str()?.split_ascii_whitespace();
    let mut next = || words.next()?.parse::<f64>().ok().filter(|n| n.is_finite());
    let angle = next()? as f32;
    let side = |n: f64| match n as i64 {
        -1 => Some(-1i8),
        0 => Some(0),
        1 => Some(1),
        _ => None,
    };
    let corner = (side(next()?)?, side(next()?)?);
    let mut stops = Vec::new();
    while let Some(argb) = next() {
        let at = next()?;
        if !(0.0..=f64::from(u32::MAX)).contains(&argb) || stops.len() == MAX_GRADIENT_STOPS {
            return None;
        }
        stops.push((argb as u32 as i32, at as f32));
    }
    (stops.len() >= 2).then_some(Gradient {
        angle,
        corner,
        stops,
    })
}

struct Node {
    kind: Kind,
    props: Map<String, Value>,
    taffy: Option<NodeId>,
    children: Vec<i32>,
    text: String,
    /// A vector node's drawing, encoded when its `vector` prop is set.
    vector: Vec<u8>,
}

/// What a view draws beyond its box: a CSS box shadow, a backdrop blur, and
/// whether it clips its children (`overflow: hidden`).
#[derive(Clone, Default, PartialEq, Debug)]
struct Effects {
    shadow_x: f32,
    shadow_y: f32,
    shadow_blur: f32,
    shadow_spread: f32,
    shadow_color: i32,
    backdrop_blur: f32,
    clip: bool,
}

#[derive(Default)]
struct Mounted {
    frame: [f32; 4],
    visual: Option<Visual>,
    effects: Option<Effects>,
    semantics: Option<Value>,
    finish: Option<Value>,
    stack: Option<Value>,
    text: Vec<u8>,
    elements: String,
    children: Vec<i32>,
}

/// Props the layout reads besides the node's taffy style.
const FITTED_PROPS: [&str; 9] = [
    "inline", "width", "height", "overflow", "table", "colspan", "nowrap", "display", "position",
];

#[derive(Default, Debug)]
pub struct CommitInfo {
    pub deleted: Vec<i32>,
    pub parse_us: u128,
    pub layout_us: u128,
    pub diff_us: u128,
    pub measures: u32,
    pub nodes: usize,
    /// The layout ran: false when the batch only changed how nodes are drawn.
    pub laid_out: bool,
    /// Values of drawings left out, coded (`E_ORBIT_SVG_VALUE: …`).
    pub warnings: Vec<String>,
}

pub struct Host {
    nodes: HashMap<i32, Node>,
    parent: HashMap<i32, i32>,
    tree: TaffyTree<i32>,
    root: Option<i32>,
    mounted_root: Option<i32>,
    mounted: HashMap<i32, Mounted>,
    spans: HashMap<i32, Vec<u8>>,
    /// By text: the elements in it (see `OP_RUNS`), when it has any.
    elements: HashMap<i32, String>,
    measure_cache: HashMap<(u64, u32), (f32, f32)>,
    /// By cell of a table: how wide it is, for its column.
    cells: HashMap<i32, table::Extent>,
    /// The views that hold inline boxes, laid out as lines.
    lines: HashSet<i32>,
    viewport: (f32, f32),
    measure: Option<MeasureFn>,
    /// The frames no longer follow the tree: the next commit lays it out.
    layout_dirty: bool,
}

impl Default for Host {
    fn default() -> Self {
        Host {
            nodes: HashMap::new(),
            parent: HashMap::new(),
            tree: TaffyTree::new(),
            root: None,
            mounted_root: None,
            mounted: HashMap::new(),
            spans: HashMap::new(),
            elements: HashMap::new(),
            measure_cache: HashMap::new(),
            cells: HashMap::new(),
            lines: HashSet::new(),
            viewport: (400.0, 800.0),
            measure: None,
            layout_dirty: true,
        }
    }
}

// ---------------------------------------------------------------- props -> style

fn num(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f as f32),
        Value::String(s) => s.trim_end_matches("px").parse::<f32>().ok(),
        _ => None,
    }
    // "inf", "NaN", or a number past f32 (1e39): not a size the views can take.
    .filter(|f| f.is_finite())
}

/// The number of a percentage ("50%" is 50), finite as `num` keeps its
/// numbers: "inf%", "NaN%" or "1e39%" is not one.
fn percent(s: &str) -> Option<f32> {
    s.trim_end_matches('%')
        .parse::<f32>()
        .ok()
        .filter(|p| p.is_finite())
}

pub fn color(v: &Value) -> Option<i32> {
    v.as_i64().map(|n| n as i32)
}

fn dimension(v: &Value) -> Dimension {
    match v {
        Value::String(s) if s.ends_with('%') => percent(s)
            .map(|p| Dimension::percent(p / 100.0))
            .unwrap_or(Dimension::auto()),
        Value::String(s) if s == "auto" => Dimension::auto(),
        _ => num(v).map(Dimension::length).unwrap_or(Dimension::auto()),
    }
}

fn length_percentage(v: &Value) -> LengthPercentage {
    match v {
        Value::String(s) if s.ends_with('%') => percent(s)
            .map(|p| LengthPercentage::percent(p / 100.0))
            .unwrap_or(LengthPercentage::length(0.0)),
        _ => LengthPercentage::length(num(v).unwrap_or(0.0)),
    }
}

fn length_percentage_auto(v: &Value) -> LengthPercentageAuto {
    match v {
        Value::String(s) if s == "auto" => LengthPercentageAuto::auto(),
        Value::String(s) if s.ends_with('%') => percent(s)
            .map(|p| LengthPercentageAuto::percent(p / 100.0))
            .unwrap_or(LengthPercentageAuto::length(0.0)),
        _ => LengthPercentageAuto::length(num(v).unwrap_or(0.0)),
    }
}

/// A min or max size. Unparseable means no bound, as it did when these took a
/// `Dimension`; a margin or inset parses `length_percentage_auto` instead,
/// where unparseable means zero.
fn size_bound(v: &Value) -> LengthPercentageAuto {
    match v {
        Value::String(s) if s.ends_with('%') => percent(s)
            .map(|p| LengthPercentageAuto::percent(p / 100.0))
            .unwrap_or(LengthPercentageAuto::auto()),
        _ => num(v)
            .map(LengthPercentageAuto::length)
            .unwrap_or(LengthPercentageAuto::auto()),
    }
}

fn align(v: &Value) -> Option<AlignItems> {
    match v.as_str()? {
        "flex-start" | "start" => Some(AlignItems::FLEX_START),
        "flex-end" | "end" => Some(AlignItems::FLEX_END),
        "center" => Some(AlignItems::CENTER),
        "stretch" => Some(AlignItems::STRETCH),
        "baseline" => Some(AlignItems::BASELINE),
        _ => None,
    }
}

fn justify(v: &Value) -> Option<JustifyContent> {
    match v.as_str()? {
        "flex-start" | "start" => Some(JustifyContent::FLEX_START),
        "flex-end" | "end" => Some(JustifyContent::FLEX_END),
        "center" => Some(JustifyContent::CENTER),
        "space-between" => Some(JustifyContent::SPACE_BETWEEN),
        "space-around" => Some(JustifyContent::SPACE_AROUND),
        "space-evenly" => Some(JustifyContent::SPACE_EVENLY),
        "stretch" => Some(JustifyContent::STRETCH),
        _ => None,
    }
}

/// A track's minimum: a length, a percentage, `auto`, `min-content` or
/// `max-content` (a flexible minimum is invalid, as in CSS).
fn min_track(v: &Value) -> Option<MinTrackSizingFunction> {
    match v {
        Value::String(s) if s.ends_with('%') => {
            percent(s).map(|p| MinTrackSizingFunction::percent(p / 100.0))
        }
        Value::String(s) => match s.as_str() {
            "auto" => Some(MinTrackSizingFunction::auto()),
            "min-content" => Some(MinTrackSizingFunction::min_content()),
            "max-content" => Some(MinTrackSizingFunction::max_content()),
            _ => None,
        },
        _ => num(v).map(MinTrackSizingFunction::length),
    }
}

/// A track's maximum: what a minimum takes, a flexible length (`1fr`) and
/// `fit-content()` (`{"fit": 120}`).
fn max_track(v: &Value) -> Option<MaxTrackSizingFunction> {
    match v {
        Value::String(s) if s.ends_with("fr") => s[..s.len() - 2]
            .parse::<f32>()
            .ok()
            .filter(|f| *f >= 0.0)
            .map(MaxTrackSizingFunction::fr),
        Value::String(s) if s.ends_with('%') => {
            percent(s).map(|p| MaxTrackSizingFunction::percent(p / 100.0))
        }
        Value::String(s) => match s.as_str() {
            "auto" => Some(MaxTrackSizingFunction::auto()),
            "min-content" => Some(MaxTrackSizingFunction::min_content()),
            "max-content" => Some(MaxTrackSizingFunction::max_content()),
            _ => None,
        },
        Value::Object(o) => match o.get("fit")? {
            Value::String(s) if s.ends_with('%') => {
                percent(s).map(|p| MaxTrackSizingFunction::fit_content_percent(p / 100.0))
            }
            f => num(f).map(MaxTrackSizingFunction::fit_content_px),
        },
        _ => num(v).map(MaxTrackSizingFunction::length),
    }
}

/// One track, as CSS reads it: `1fr` is `minmax(auto, 1fr)`,
/// `fit-content(x)` is `minmax(auto, fit-content(x))`, `{"min", "max"}` is
/// `minmax()`, anything else is both its minimum and its maximum.
fn track(v: &Value) -> Option<TrackSizingFunction> {
    if let Value::Object(o) = v {
        if let (Some(lo), Some(hi)) = (o.get("min"), o.get("max")) {
            return Some(MinMax {
                min: min_track(lo)?,
                max: max_track(hi)?,
            });
        }
    }
    let max = max_track(v)?;
    let min = min_track(v).unwrap_or(MinTrackSizingFunction::auto());
    Some(MinMax { min, max })
}

/// The tracks orbit's JS sends as JSON text (`gridTemplateColumns`), or
/// none when the text does not read: the box keeps an implicit grid.
fn track_list(props: &Map<String, Value>, key: &str) -> Option<Vec<Value>> {
    let text = props.get(key)?.as_str()?;
    match serde_json::from_str::<Value>(text).ok()? {
        Value::Array(list) => Some(list),
        _ => None,
    }
}

fn template(props: &Map<String, Value>, key: &str) -> Vec<GridTemplateComponent<String>> {
    let Some(list) = track_list(props, key) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(list.len());
    for entry in &list {
        if let Some(rep) = entry.get("repeat") {
            let count = match rep {
                Value::String(s) if s == "auto-fill" => RepetitionCount::AutoFill,
                Value::String(s) if s == "auto-fit" => RepetitionCount::AutoFit,
                n => match num(n) {
                    Some(n) if n >= 1.0 => RepetitionCount::Count(n as u16),
                    _ => return Vec::new(),
                },
            };
            let Some(tracks) = entry
                .get("tracks")
                .and_then(Value::as_array)
                .and_then(|t| t.iter().map(track).collect::<Option<Vec<_>>>())
            else {
                return Vec::new();
            };
            out.push(GridTemplateComponent::Repeat(GridTemplateRepetition {
                count,
                tracks,
                line_names: Vec::new(),
            }));
        } else {
            match track(entry) {
                Some(t) => out.push(GridTemplateComponent::Single(t)),
                None => return Vec::new(),
            }
        }
    }
    out
}

fn auto_tracks(props: &Map<String, Value>, key: &str) -> Vec<TrackSizingFunction> {
    track_list(props, key)
        .and_then(|list| list.iter().map(track).collect::<Option<Vec<_>>>())
        .unwrap_or_default()
}

/// A grid line: a line number (`2`, `-1`), `"span n"` or `"auto"`.
fn placement(v: Option<&Value>) -> GridPlacement<String> {
    match v {
        Some(Value::String(s)) => s
            .strip_prefix("span ")
            .and_then(|n| n.trim().parse::<u16>().ok())
            .filter(|n| *n > 0)
            .map(GridPlacement::Span)
            .unwrap_or(GridPlacement::Auto),
        Some(v) => match num(v) {
            Some(n) if n != 0.0 && n.fract() == 0.0 && n.abs() <= i16::MAX as f32 => {
                GridPlacement::Line((n as i16).into())
            }
            _ => GridPlacement::Auto,
        },
        None => GridPlacement::Auto,
    }
}

/// A four-sided shorthand's prop names: all, horizontal, vertical, left,
/// start, right, end, top, bottom.
type SideNames = [&'static str; 9];

macro_rules! side_names {
    ($prefix:literal, $suffix:literal) => {
        [
            concat!($prefix, $suffix),
            concat!($prefix, "Horizontal", $suffix),
            concat!($prefix, "Vertical", $suffix),
            concat!($prefix, "Left", $suffix),
            concat!($prefix, "Start", $suffix),
            concat!($prefix, "Right", $suffix),
            concat!($prefix, "End", $suffix),
            concat!($prefix, "Top", $suffix),
            concat!($prefix, "Bottom", $suffix),
        ]
    };
}

// Written out once: building each name for each node was ~2 ms of a
// 100-row commit (story 04-04).
const PADDING: SideNames = side_names!("padding", "");
const MARGIN: SideNames = side_names!("margin", "");
const BORDER: SideNames = side_names!("border", "Width");

/// Four-sided shorthand in React Native's precedence: side > axis > all.
fn sides<T: Copy>(
    props: &Map<String, Value>,
    names: &SideNames,
    zero: T,
    parse: fn(&Value) -> T,
) -> Rect<T> {
    // A prop taken off a node arrives as null: that side is no longer set.
    let get = |i: usize| props.get(names[i]).filter(|v| !v.is_null()).map(parse);
    let all = get(0).unwrap_or(zero);
    let horizontal = get(1).unwrap_or(all);
    let vertical = get(2).unwrap_or(all);
    Rect {
        left: get(3).or_else(|| get(4)).unwrap_or(horizontal),
        right: get(5).or_else(|| get(6)).unwrap_or(horizontal),
        top: get(7).unwrap_or(vertical),
        bottom: get(8).unwrap_or(vertical),
    }
}

fn style_of(props: &Map<String, Value>) -> Style {
    // React Native's defaults, not CSS's: column, no shrink, and relative
    // positioning — insets apply to every box and an absolute child is placed
    // in its parent, not in the nearest positioned ancestor (taffy, like CSS,
    // defaults to `static` since 0.15).
    let mut s = Style {
        flex_direction: FlexDirection::Column,
        flex_shrink: 0.0,
        position: Position::Relative,
        ..Style::default()
    };
    if let Some(v) = props.get("flexDirection").and_then(Value::as_str) {
        s.flex_direction = match v {
            "row" => FlexDirection::Row,
            "row-reverse" => FlexDirection::RowReverse,
            "column-reverse" => FlexDirection::ColumnReverse,
            _ => FlexDirection::Column,
        };
    }
    if props.get("flexWrap").and_then(Value::as_str) == Some("wrap") {
        s.flex_wrap = FlexWrap::Wrap;
    }
    if let Some(f) = props.get("flex").and_then(num) {
        if f > 0.0 {
            s.flex_grow = f;
            s.flex_shrink = 1.0;
            s.flex_basis = Dimension::length(0.0);
        }
    }
    if let Some(f) = props.get("flexGrow").and_then(num) {
        s.flex_grow = f;
    }
    if let Some(f) = props.get("flexShrink").and_then(num) {
        s.flex_shrink = f;
    }
    if let Some(v) = props.get("flexBasis") {
        s.flex_basis = dimension(v);
    }
    // `normal` is what an unset value meant: stretch for align-items, start
    // for justify-content, in a flex container.
    s.align_items = props
        .get("alignItems")
        .and_then(align)
        .unwrap_or(AlignItems::NORMAL);
    s.align_self = props.get("alignSelf").and_then(align);
    s.justify_content = props
        .get("justifyContent")
        .and_then(justify)
        .unwrap_or(JustifyContent::NORMAL);
    s.align_content = props
        .get("alignContent")
        .and_then(justify)
        .unwrap_or(AlignContent::NORMAL);
    for (key, slot) in [("width", &mut s.size.width), ("height", &mut s.size.height)] {
        if let Some(v) = props.get(key) {
            *slot = dimension(v);
        }
    }
    for (key, slot) in [
        ("minWidth", &mut s.min_size.width),
        ("minHeight", &mut s.min_size.height),
        ("maxWidth", &mut s.max_size.width),
        ("maxHeight", &mut s.max_size.height),
    ] {
        if let Some(v) = props.get(key) {
            *slot = size_bound(v);
        }
    }
    s.padding = sides(
        props,
        &PADDING,
        LengthPercentage::length(0.0),
        length_percentage,
    );
    s.margin = sides(
        props,
        &MARGIN,
        LengthPercentageAuto::length(0.0),
        length_percentage_auto,
    );
    s.border = sides(
        props,
        &BORDER,
        LengthPercentage::length(0.0),
        length_percentage,
    );
    let gap = props
        .get("gap")
        .map(length_percentage)
        .unwrap_or(LengthPercentage::length(0.0));
    s.gap = Size {
        width: props.get("columnGap").map(length_percentage).unwrap_or(gap),
        height: props.get("rowGap").map(length_percentage).unwrap_or(gap),
    };
    if props.get("position").and_then(Value::as_str) == Some("absolute") {
        s.position = Position::Absolute;
    }
    s.inset = Rect {
        left: props
            .get("left")
            .map(length_percentage_auto)
            .unwrap_or(LengthPercentageAuto::auto()),
        right: props
            .get("right")
            .map(length_percentage_auto)
            .unwrap_or(LengthPercentageAuto::auto()),
        top: props
            .get("top")
            .map(length_percentage_auto)
            .unwrap_or(LengthPercentageAuto::auto()),
        bottom: props
            .get("bottom")
            .map(length_percentage_auto)
            .unwrap_or(LengthPercentageAuto::auto()),
    };
    s.aspect_ratio = props.get("aspectRatio").and_then(num);
    match props.get("display").and_then(Value::as_str) {
        Some("none") => s.display = Display::None,
        Some("grid") => {
            s.display = Display::Grid;
            s.grid_template_columns = template(props, "gridTemplateColumns");
            s.grid_template_rows = template(props, "gridTemplateRows");
            s.grid_auto_columns = auto_tracks(props, "gridAutoColumns");
            s.grid_auto_rows = auto_tracks(props, "gridAutoRows");
            s.grid_auto_flow = match props.get("gridAutoFlow").and_then(Value::as_str) {
                Some("column") => GridAutoFlow::Column,
                Some("row dense") => GridAutoFlow::RowDense,
                Some("column dense") => GridAutoFlow::ColumnDense,
                _ => GridAutoFlow::Row,
            };
            s.justify_items = props
                .get("justifyItems")
                .and_then(align)
                .unwrap_or(AlignItems::NORMAL);
        }
        _ => {}
    }
    // An item's place in its grid parent; a flex parent ignores it.
    s.grid_column = Line {
        start: placement(props.get("gridColumnStart")),
        end: placement(props.get("gridColumnEnd")),
    };
    s.grid_row = Line {
        start: placement(props.get("gridRowStart")),
        end: placement(props.get("gridRowEnd")),
    };
    s.justify_self = props.get("justifySelf").and_then(align);
    table::apply(props, &mut s);
    s
}

/// A node's CSS `translate`, in its parent: dp, and percents of its own size.
/// It moves what is drawn and pressed, and nothing around it.
fn shifted(props: &Map<String, Value>, layout: &taffy::Layout) -> (f32, f32) {
    let read = |key: &str| props.get(key).and_then(num).unwrap_or(0.0);
    let Size { width, height } = layout.size;
    (
        layout.location.x + read("shiftX") + width * read("shiftXPercent") / 100.0,
        layout.location.y + read("shiftY") + height * read("shiftYPercent") / 100.0,
    )
}

/// Where an inline box goes on its line; `None` for any other.
fn inline_at(props: &Map<String, Value>) -> Option<AlignItems> {
    Some(match props.get("inline").and_then(Value::as_str)? {
        "center" => AlignItems::CENTER,
        "right" | "end" => AlignItems::FLEX_END,
        _ => AlignItems::FLEX_START,
    })
}

/// A scroll view does not grow to its content: its content child does, and
/// the platform scrolls that child inside the view's frame.
fn style_for(kind: Kind, props: &Map<String, Value>) -> Style {
    let mut s = style_of(props);
    if kind == Kind::Scroll {
        s.overflow = taffy::geometry::Point {
            x: taffy::style::Overflow::Visible,
            y: taffy::style::Overflow::Scroll,
        };
        s.scrollbar_width = 0.0;
    }
    s
}

fn visual_of(props: &Map<String, Value>) -> Visual {
    let border = sides(props, &BORDER, 0.0, |v| num(v).unwrap_or(0.0));
    Visual {
        background: props.get("backgroundColor").and_then(color),
        border_color: props.get("borderColor").and_then(color),
        border: [border.top, border.right, border.bottom, border.left],
        radius: props.get("borderRadius").and_then(num).unwrap_or(0.0),
        opacity: props.get("opacity").and_then(num).unwrap_or(1.0),
        gradient: props.get("backgroundGradient").and_then(gradient),
    }
}

/// The gestures a node's handlers ask for (see `gesture`).
fn gesture_flags(props: &Map<String, Value>) -> u8 {
    props
        .get("gestures")
        .and_then(Value::as_u64)
        .map(|n| (n & 0xff) as u8)
        .unwrap_or(0)
}

/// The haptic feedback a press on the node gives, 0 for none (see `gesture`).
fn haptic_of(props: &Map<String, Value>) -> u8 {
    props
        .get("haptic")
        .and_then(Value::as_u64)
        .and_then(|n| u8::try_from(n).ok())
        .unwrap_or(0)
}

fn effects_of(props: &Map<String, Value>) -> Effects {
    let length = |key: &str| props.get(key).and_then(num).unwrap_or(0.0);
    Effects {
        shadow_x: length("shadowX"),
        shadow_y: length("shadowY"),
        shadow_blur: length("shadowBlur").max(0.0),
        shadow_spread: length("shadowSpread"),
        shadow_color: props.get("shadowColor").and_then(color).unwrap_or(0),
        backdrop_blur: length("backdropBlur").max(0.0),
        clip: props.get("overflow").and_then(Value::as_str) == Some("hidden"),
    }
}

fn text_style_of(props: &Map<String, Value>) -> TextStyle {
    TextStyle {
        color: props.get("color").and_then(color),
        size: props.get("fontSize").and_then(num),
        weight: props.get("fontWeight").and_then(|w| match w {
            Value::String(s) if s == "bold" => Some(700),
            Value::String(s) if s == "normal" => Some(400),
            Value::String(s) => s.parse::<u16>().ok(),
            Value::Number(n) => n.as_u64().map(|n| n as u16),
            _ => None,
        }),
        italic: props
            .get("fontStyle")
            .and_then(Value::as_str)
            .map(|s| s == "italic"),
        decoration: props
            .get("textDecoration")
            .and_then(Value::as_str)
            .map(|s| {
                (i32::from(s.contains("underline")) << 2)
                    | (i32::from(s.contains("line-through")) << 3)
            }),
        line_height: props.get("lineHeight").and_then(num),
        align: props
            .get("textAlign")
            .and_then(Value::as_str)
            .map(|s| match s {
                "center" => 1,
                "right" => 2,
                _ => 0,
            }),
        family: props
            .get("fontFamily")
            .and_then(Value::as_str)
            .map(str::to_owned),
        letter_spacing: props.get("letterSpacing").and_then(num),
    }
}

/// A run's family, after its flags: its length in bytes, then UTF-8; empty
/// for the platform's default.
fn put_family(out: &mut Vec<u8>, style: &TextStyle) {
    let family = style.family.as_deref().unwrap_or("");
    put_i32(out, family.len() as i32);
    out.extend_from_slice(family.as_bytes());
}

// ---------------------------------------------------------------- encoding

/// A run's flags: bit 0 bold (600 and up), bit 1 italic, bits 4 to 13 the
/// weight.
fn run_flags(style: &TextStyle) -> i32 {
    let weight = i32::from(style.weight.unwrap_or(400).clamp(1, 1000));
    i32::from(weight >= 600)
        | (i32::from(style.italic.unwrap_or(false)) << 1)
        | style.decoration.unwrap_or(0)
        | (weight << 4)
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

const DEFAULT_INPUT_WIDTH: f32 = 160.0;
/// The most rows a field is measured on: one sample line per row is built,
/// so a `rows` from data must not size an allocation.
const MAX_INPUT_ROWS: f32 = 1000.0;

/// What a text field is measured with: one sample line per row, in its font.
fn encode_input_sample(props: &Map<String, Value>) -> Vec<u8> {
    let style = text_style_of(props);
    let rows = props
        .get("rows")
        .and_then(num)
        // `num` leaves NaN and inf out: the default single row.
        .map(|r| r.clamp(1.0, MAX_INPUT_ROWS) as usize)
        .unwrap_or(1);
    // Sized by its content (CSS field-sizing): measured on what it holds,
    // wraps included, so it grows with its lines; empty, it keeps its rows.
    let content = props
        .get("measureText")
        .or_else(|| props.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let sized_by_content = props.get("fieldSizing").and_then(Value::as_str) == Some("content");
    let sample = if sized_by_content && !content.is_empty() {
        content.to_owned()
    } else {
        vec!["Mg"; rows].join("\n")
    };
    let mut out = vec![0u8];
    put_f32(&mut out, style.line_height.unwrap_or(0.0));
    put_i32(&mut out, 1);
    put_i32(&mut out, style.color.unwrap_or(0xFF00_0000u32 as i32));
    put_f32(&mut out, style.size.unwrap_or(14.0));
    let flags = run_flags(&style);
    put_i32(&mut out, flags);
    put_family(&mut out, &style);
    put_f32(&mut out, style.letter_spacing.unwrap_or(0.0));
    put_i32(&mut out, sample.len() as i32);
    out.extend_from_slice(sample.as_bytes());
    out
}

/// A text's mount payload: how far its box holds it from its left, top, right
/// and bottom edges (border and padding, dp), then its runs; none when empty.
fn encode_text_box(runs: &[u8], layout: &taffy::Layout) -> Vec<u8> {
    let (b, p) = (layout.border, layout.padding);
    let mut out = Vec::with_capacity(16 + runs.len());
    for inset in [
        b.left + p.left,
        b.top + p.top,
        b.right + p.right,
        b.bottom + p.bottom,
    ] {
        put_f32(&mut out, inset);
    }
    out.extend_from_slice(runs);
    out
}

/// A text field's mount payload: its props as JSON, plus the padding taffy
/// placed around its text (the platform field insets its text by it).
fn encode_input(props: &Map<String, Value>, layout: &taffy::Layout) -> Vec<u8> {
    let mut field = Map::new();
    for key in [
        "placeholder",
        "placeholderColor",
        "multiline",
        "rows",
        "secure",
        "keyboard",
        "maxLength",
        "editable",
        "readOnly",
        "takesFiles",
        "spellcheck",
        "autocomplete",
        "text",
        "textVersion",
        "fontSize",
        "color",
        "fontWeight",
        "fontStyle",
        "fontFamily",
        "letterSpacing",
        "textAlign",
    ] {
        if let Some(v) = props.get(key) {
            field.insert(key.to_owned(), v.clone());
        }
    }
    let p = layout.padding;
    field.insert(
        "padding".to_owned(),
        serde_json::json!([p.left, p.top, p.right, p.bottom]),
    );
    Value::Object(field).to_string().into_bytes()
}

/// An image's mount payload: where it comes from, how it fits its box, how
/// it is scaled, and what a screen reader says. Its frame and corners travel
/// as for any view.
fn encode_image(props: &Map<String, Value>) -> Vec<u8> {
    let text = |key: &str| props.get(key).and_then(Value::as_str).unwrap_or("");
    let mut image = serde_json::json!({
        "src": text("src"),
        "fit": match text("objectFit") {
            fit @ ("cover" | "contain" | "none" | "scale-down") => fit,
            _ => "fill",
        },
        // `pixelated` (and `crisp-edges`, which browsers draw the same way
        // for a scaled-up image): every source pixel a block of one colour,
        // as pixel art wants. Anything else is smoothed.
        "rendering": match text("imageRendering") {
            "pixelated" | "crisp-edges" => "pixelated",
            _ => "auto",
        },
        "alt": text("alt"),
    });
    // One rectangle of the image shown as the whole (`object-view-box`, as
    // styles.ts normalized it): a sprite cut from an atlas.
    let view_box = text("objectViewBox");
    if !view_box.is_empty() {
        image["viewBox"] = Value::from(view_box);
    }
    image.to_string().into_bytes()
}

impl Host {
    fn set_measure(&mut self, measure: MeasureFn) {
        self.measure = Some(measure);
    }

    fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
    }

    /// The attributed text of a Text node: its runs with inherited styles.
    /// Refused (`E_ORBIT_TREE_TOO_DEEP`) when its runs nest past MAX_DEPTH
    /// or go round a cycle, as `check_depth` refuses such views.
    fn encode_text(&self, tag: i32) -> Result<(Vec<u8>, String), String> {
        if let Some(node) = self.nodes.get(&tag) {
            if node.kind == Kind::TextInput {
                return Ok((encode_input_sample(&node.props), String::new()));
            }
        }
        let mut runs: Vec<(TextStyle, String)> = Vec::new();
        let Some(node) = self.nodes.get(&tag) else {
            return Ok((Vec::new(), String::new()));
        };
        let base = text_style_of(&node.props);
        let mut walk = RunWalk {
            done: HashSet::new(),
            path: HashSet::from([tag]),
            len: 0,
            elements: Vec::new(),
        };
        self.collect_runs(&node.children, &base, &mut runs, 0, &mut walk)?;
        // No text, no line: 0 dp tall, as in CSS.
        if runs.iter().all(|(_, text)| text.is_empty()) {
            return Ok((Vec::new(), String::new()));
        }
        let mut out = Vec::new();
        out.push(base.align.unwrap_or(0));
        put_f32(&mut out, base.line_height.unwrap_or(0.0));
        put_i32(&mut out, runs.len() as i32);
        for (style, text) in runs {
            put_i32(&mut out, style.color.unwrap_or(0xFF00_0000u32 as i32));
            put_f32(&mut out, style.size.unwrap_or(14.0));
            let flags = run_flags(&style);
            put_i32(&mut out, flags);
            put_family(&mut out, &style);
            put_f32(&mut out, style.letter_spacing.unwrap_or(0.0));
            put_i32(&mut out, text.len() as i32);
            out.extend_from_slice(text.as_bytes());
        }
        if walk.elements.is_empty() {
            return Ok((out, String::new()));
        }
        let said = walk.elements.iter().map(|&(tag, start, end)| {
            let node = self.nodes.get(&tag);
            let mut says = node.and_then(|n| n.props.get("semantics")).cloned();
            // The colour behind its words, and how round its corners are.
            let look = node.map(|n| visual_of(&n.props)).unwrap_or_default();
            if let (Some(Value::Object(says)), Some(fill)) = (&mut says, look.background) {
                says.insert("fill".to_owned(), Value::from(fill));
                says.insert("round".to_owned(), Value::from(look.radius));
            }
            serde_json::json!([tag, start, end, says])
        });
        Ok((out, Value::Array(said.collect()).to_string()))
    }

    /// A text's runs, nested spans flattened. `check_depth` walks only the
    /// layout tree, which runs are not part of, so the depth is bounded here:
    /// the recursion stops at MAX_DEPTH levels and the commit is refused,
    /// before the stack could overflow (orbit's JS cuts its trees above that
    /// and never sends one). A span that lists one of the spans it lies in
    /// goes round a cycle and is refused too; a node a bad batch listed under
    /// two spans is read once.
    fn collect_runs(
        &self,
        children: &[i32],
        inherited: &TextStyle,
        runs: &mut Vec<(TextStyle, String)>,
        depth: usize,
        walk: &mut RunWalk,
    ) -> Result<(), String> {
        if depth >= MAX_DEPTH {
            return Err(format!(
                "E_ORBIT_TREE_TOO_DEEP: a text's spans nest more than {MAX_DEPTH} levels deep, \
                 more than the host lays out"
            ));
        }
        for &child in children {
            if walk.path.contains(&child) {
                return Err("E_ORBIT_TREE_TOO_DEEP: a text's spans go round a cycle".to_owned());
            }
            if !walk.done.insert(child) {
                continue;
            }
            let Some(node) = self.nodes.get(&child) else {
                continue;
            };
            match node.kind {
                Kind::RawText => {
                    walk.len += node.text.len();
                    runs.push((inherited.clone(), node.text.clone()));
                }
                Kind::VirtualText | Kind::Text => {
                    let style = text_style_of(&node.props).over(inherited);
                    walk.path.insert(child);
                    let says = node.props.get("semantics").is_some_and(Value::is_object);
                    let at = walk.elements.len();
                    if says {
                        walk.elements.push((child, walk.len, walk.len));
                    }
                    self.collect_runs(&node.children, &style, runs, depth + 1, walk)?;
                    if says {
                        walk.elements[at].2 = walk.len;
                    }
                    walk.path.remove(&child);
                }
                Kind::View | Kind::Scroll | Kind::TextInput | Kind::Image | Kind::Vector => {}
            }
        }
        Ok(())
    }

    /// The Text nodes the touched nodes belong to (a Text its own). Each
    /// node's owner is found once, whatever number of touched nodes lie
    /// below it, so a long chain of spans costs its length, not its square.
    /// A walk longer than the tree is large is going round a cycle a bad
    /// batch made: those nodes belong to no text.
    fn owning_texts(&self, touched: &[i32]) -> HashSet<i32> {
        let mut owner: HashMap<i32, Option<i32>> = HashMap::new();
        let mut texts = HashSet::new();
        let mut path = Vec::new();
        for &tag in touched {
            let mut at = tag;
            path.clear();
            let found = loop {
                if let Some(&known) = owner.get(&at) {
                    break known;
                }
                let Some(node) = self.nodes.get(&at) else {
                    break None;
                };
                if matches!(node.kind, Kind::Text | Kind::TextInput) {
                    break Some(at);
                }
                if path.len() > self.nodes.len() {
                    break None;
                }
                path.push(at);
                match self.parent.get(&at) {
                    Some(&parent) => at = parent,
                    None => break None,
                }
            };
            for &node in &path {
                owner.insert(node, found);
            }
            if let Some(text) = found {
                texts.insert(text);
            }
        }
        texts
    }

    /// Where nodes were laid out: `[x, y, width, height]` in the root's
    /// coordinates (a scroll view's offset left out), or null for a tag with
    /// no layout. A lazy list reads its rows' heights and its viewport here.
    pub fn frames(&self, tags: &[i32]) -> Vec<Option<[f32; 4]>> {
        tags.iter()
            .map(|&tag| {
                let node = self.nodes.get(&tag)?;
                let own = self.tree.layout(node.taffy?).ok()?;
                let (mut x, mut y) = shifted(&node.props, own);
                let mut at = tag;
                let mut steps = 0;
                while let Some(&parent) = self.parent.get(&at) {
                    // A cycle a bad batch made (see `owning_texts`).
                    steps += 1;
                    if steps > self.nodes.len() {
                        return None;
                    }
                    if let Some((node, id)) =
                        self.nodes.get(&parent).and_then(|n| Some((n, n.taffy?)))
                    {
                        let (dx, dy) = shifted(&node.props, self.tree.layout(id).ok()?);
                        x += dx;
                        y += dy;
                    }
                    at = parent;
                }
                Some([x, y, own.size.width, own.size.height])
            })
            .collect()
    }

    /// `width: fit-content` in a column that stretches its children, or
    /// `height: fit-content` in such a row: aligned at the start, which leaves
    /// the box as large as its content.
    fn fit_contents(&mut self) -> Result<(), String> {
        // The views that hold inline boxes, and nothing else or not.
        let mut lines: HashMap<i32, (Option<AlignItems>, bool)> = HashMap::new();
        for (tag, node) in &self.nodes {
            let held = node.children.iter().filter_map(|c| self.nodes.get(c));
            let mut at = None;
            let mut alone = true;
            for child in held {
                let says = |key: &str| child.props.get(key).and_then(Value::as_str);
                if says("position") == Some("absolute") || says("display") == Some("none") {
                    continue;
                }
                match inline_at(&child.props) {
                    Some(place) => at = Some(place),
                    None => alone = false,
                }
            }
            if at.is_some() {
                lines.insert(*tag, (at, alone));
            }
        }
        let before = std::mem::take(&mut self.lines);
        self.lines = lines.keys().copied().collect();
        for (tag, node) in &self.nodes {
            let fits =
                |key: &str| node.props.get(key).and_then(Value::as_str) == Some("fit-content");
            let (wide, high) = (fits("width"), fits("height"));
            let clips = node.props.get("overflow").and_then(Value::as_str) == Some("hidden");
            let inline = inline_at(&node.props);
            let line = lines.get(tag).filter(|line| line.1);
            let flows = inline.is_some() || line.is_some() || before.contains(tag);
            let Some(id) = node.taffy.filter(|_| wide || high || clips || flows) else {
                continue;
            };
            // Only a grid's item is laid out by whether it clips.
            let clips = clips
                && node.kind != Kind::Scroll
                && self.tree.parent(id).is_some_and(|parent| {
                    let around = self.tree.style(parent);
                    around.is_ok_and(|around| around.display == Display::Grid)
                });
            if !(wide || high || clips || flows) {
                continue;
            }
            let mut style = style_for(node.kind, &node.props);
            if let Some(parent) = self.tree.parent(id) {
                let around = self.tree.style(parent).map_err(|e| e.to_string())?;
                let row = matches!(
                    around.flex_direction,
                    FlexDirection::Row | FlexDirection::RowReverse
                );
                let align = style.align_self.unwrap_or(around.align_items);
                if around.display == Display::Grid {
                    // What clips may be smaller than what it holds.
                    if clips {
                        style.overflow.x = taffy::style::Overflow::Hidden;
                        style.overflow.y = taffy::style::Overflow::Hidden;
                    }
                    if wide && style.justify_self.is_none() {
                        style.justify_self = Some(AlignItems::START);
                    }
                    if high && style.align_self.is_none() {
                        style.align_self = Some(AlignItems::START);
                    }
                } else if (if row { high } else { wide })
                    && matches!(align, AlignItems::NORMAL | AlignItems::STRETCH)
                {
                    style.align_self = Some(AlignItems::FLEX_START);
                }
            }
            let around = self.parent.get(tag).and_then(|parent| lines.get(parent));
            if let (Some(place), Some((_, false))) = (inline, around) {
                // Beside blocks: a line of its own.
                style.align_self = Some(place);
            }
            if let Some((Some(place), _)) = line {
                // A cell places its lines as it would what it holds.
                style.align_content = style.justify_content;
                if style.align_content == JustifyContent::NORMAL {
                    style.align_content = JustifyContent::FLEX_START;
                }
                style.flex_direction = FlexDirection::Row;
                style.flex_wrap = FlexWrap::Wrap;
                style.align_items = AlignItems::CENTER;
                style.justify_content = match *place {
                    AlignItems::CENTER => JustifyContent::CENTER,
                    AlignItems::FLEX_END => JustifyContent::FLEX_END,
                    _ => JustifyContent::FLEX_START,
                };
            }
            if self.tree.style(id).map_err(|e| e.to_string())? != &style {
                self.tree.set_style(id, style).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// Lay a node out with what it holds; how many texts were measured.
    fn lay_out(
        &mut self,
        id: NodeId,
        room: Size<AvailableSpace>,
        inputs: &HashSet<i32>,
    ) -> Result<u32, String> {
        let Host {
            tree,
            spans,
            measure_cache,
            measure,
            ..
        } = self;
        let measure = *measure;
        let mut measures = 0u32;
        tree.compute_layout_with_measure(id, room, |input, _id, ctx, style| {
            // Since taffy 0.14 the leaf's box model (padding, border,
            // min/max, aspect ratio) is the caller's: compute_leaf_layout
            // applies it around the content measure, as taffy did itself.
            let tag = ctx.map(|t| *t);
            taffy::compute_leaf_layout(
                input,
                style,
                |_, _| 0.0,
                |known, available| {
                    if let (Some(w), Some(h)) = (known.width, known.height) {
                        return Size {
                            width: w,
                            height: h,
                        };
                    }
                    let Some(tag) = tag else {
                        return Size::ZERO;
                    };
                    let Some(encoded) = spans.get(&tag).filter(|s| !s.is_empty()) else {
                        return Size::ZERO;
                    };
                    let max_width = known.width.unwrap_or(match available.width {
                        AvailableSpace::Definite(w) => w,
                        AvailableSpace::MinContent => 0.0,
                        AvailableSpace::MaxContent => f32::INFINITY,
                    });
                    let mut hasher = DefaultHasher::new();
                    encoded.hash(&mut hasher);
                    let hash = hasher.finish();
                    let mut call = |width: f32| {
                        measures += 1;
                        match measure {
                            Some(f) => {
                                let packed = f(encoded.as_ptr(), encoded.len(), width);
                                (
                                    f32::from_bits((packed >> 32) as u32),
                                    f32::from_bits(packed as u32),
                                )
                            }
                            // Desktop tests: 7 dp per byte, 16 dp per line.
                            None => ((encoded.len() as f32 * 7.0).min(width), 16.0),
                        }
                    };
                    // One platform call per text in the common case: its natural
                    // size answers every constraint at least that wide. Only a
                    // narrower constraint (wrapping) costs another call.
                    let natural = *measure_cache
                        .entry((hash, f32::INFINITY.to_bits()))
                        .or_insert_with(|| call(f32::INFINITY));
                    let (w, h) = if max_width >= natural.0 {
                        natural
                    } else {
                        *measure_cache
                            .entry((hash, max_width.to_bits()))
                            .or_insert_with(|| call(max_width))
                    };
                    // A field is as wide as its box says, like an HTML input:
                    // its text does not size it. 160 dp when nothing does.
                    let w = if inputs.contains(&tag) {
                        DEFAULT_INPUT_WIDTH
                    } else {
                        w
                    };
                    Size {
                        width: known.width.unwrap_or(w),
                        height: known.height.unwrap_or(h),
                    }
                },
            )
        })
        .map_err(|e| e.to_string())?;
        Ok(measures)
    }

    /// The columns of each table, from its cells, given to each of its rows.
    /// Only the cells that changed are measured again.
    fn fit_tables(&mut self, inputs: &HashSet<i32>) -> Result<u32, String> {
        let part = |node: &Node| table::part(&node.props);
        let mut tables: Vec<(usize, i32)> = Vec::new();
        for (tag, node) in &self.nodes {
            if part(node) == Some(table::Part::Table) {
                let mut depth = 0;
                let mut at = *tag;
                while let Some(up) = self.parent.get(&at).filter(|_| depth < MAX_DEPTH) {
                    depth += 1;
                    at = *up;
                }
                tables.push((depth, *tag));
            }
        }
        if tables.is_empty() {
            self.cells.clear();
            return Ok(0);
        }
        let nodes = &self.nodes;
        self.cells.retain(|tag, _| nodes.contains_key(tag));
        // A table in a cell before the one it is in.
        tables.sort_unstable_by(|a, b| b.cmp(a));
        let mut measures = 0;
        for (_, table) in tables {
            let mut rows: Vec<i32> = Vec::new();
            // Each cell: its tag, its column, how many it covers.
            let mut cells: Vec<(i32, usize, usize)> = Vec::new();
            let mut seen: HashSet<i32> = HashSet::new();
            let mut stack = vec![table];
            while let Some(tag) = stack.pop() {
                let Some(node) = self.nodes.get(&tag).filter(|_| seen.insert(tag)) else {
                    continue;
                };
                match part(node) {
                    Some(table::Part::Table) if tag != table => continue,
                    Some(table::Part::Row) => {
                        rows.push(tag);
                        let mut at = 0;
                        for child in &node.children {
                            let Some(cell) = self.nodes.get(child) else {
                                continue;
                            };
                            let hidden =
                                cell.props.get("display").and_then(Value::as_str) == Some("none");
                            if part(cell) == Some(table::Part::Cell) && !hidden {
                                let span = table::span(&cell.props);
                                cells.push((*child, at, span));
                                at += span;
                            }
                        }
                    }
                    _ => stack.extend(&node.children),
                }
            }
            for (tag, _, _) in &cells {
                let Some(id) = self.nodes.get(tag).and_then(|n| n.taffy) else {
                    continue;
                };
                let same = !self.tree.dirty(id).map_err(|e| e.to_string())?;
                if same && self.cells.contains_key(tag) {
                    continue;
                }
                let mut wide = [0.0; 2];
                let rooms = [AvailableSpace::MinContent, AvailableSpace::MaxContent];
                for (wide, width) in wide.iter_mut().zip(rooms) {
                    let height = AvailableSpace::MaxContent;
                    measures += self.lay_out(id, Size { width, height }, inputs)?;
                    *wide = self.tree.unrounded_layout(id).size.width.ceil();
                }
                let [min, max] = wide;
                let whole = self.nodes[tag].props.get("nowrap").and_then(num) == Some(1.0);
                let min = if whole { max } else { min };
                self.cells.insert(*tag, table::Extent { min, max });
            }
            let mut columns = table::Columns::default();
            let extent = |tag: &i32| self.cells.get(tag).copied().unwrap_or_default();
            for (tag, at, _) in cells.iter().filter(|cell| cell.2 == 1) {
                columns.single(*at, extent(tag), &self.nodes[tag].props);
            }
            for (tag, at, span) in cells.iter().filter(|cell| cell.2 > 1) {
                columns.spanning(*at, *span, extent(tag));
            }
            let tracks = columns.tracks();
            for row in rows {
                let node = &self.nodes[&row];
                let Some(id) = node.taffy else { continue };
                let mut style = style_for(node.kind, &node.props);
                style.grid_template_columns = tracks.clone();
                if self.tree.style(id).map_err(|e| e.to_string())? != &style {
                    self.tree.set_style(id, style).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(measures)
    }

    /// Refuse a tree taffy would recurse into deeper than `MAX_DEPTH`: the
    /// paths taffy follows, walked without recursion. A node reached again
    /// (two parents) is not walked twice; a cycle never ends, so it is
    /// refused as too deep.
    fn check_depth(&self, root: NodeId) -> Result<(), String> {
        let too_deep = || {
            format!(
                "E_ORBIT_TREE_TOO_DEEP: the views nest more than {MAX_DEPTH} levels deep, \
                 more than the host lays out"
            )
        };
        // The levels below and including each node walked whole.
        let mut height: HashMap<NodeId, usize> = HashMap::new();
        // The path being walked: each node, its children, the next one to visit,
        // and the tallest child seen so far.
        let children = |id: NodeId| self.tree.children(id).unwrap_or_default();
        let mut path: Vec<(NodeId, Vec<NodeId>, usize, usize)> = vec![(root, children(root), 0, 0)];
        while let Some(top) = path.last_mut() {
            let (id, kids, next, tallest) = (top.0, &top.1, top.2, top.3);
            if let Some(&child) = kids.get(next) {
                top.2 += 1;
                let level = path.len() + 1;
                if let Some(&h) = height.get(&child) {
                    if level - 1 + h > MAX_DEPTH {
                        return Err(too_deep());
                    }
                    if let Some(top) = path.last_mut() {
                        top.3 = top.3.max(h);
                    }
                    continue;
                }
                if level > MAX_DEPTH {
                    return Err(too_deep());
                }
                path.push((child, children(child), 0, 0));
            } else {
                path.pop();
                height.insert(id, tallest + 1);
                if let Some(parent) = path.last_mut() {
                    parent.3 = parent.3.max(tallest + 1);
                }
            }
        }
        Ok(())
    }

    pub fn commit(&mut self, ops_json: &[u8], out: &mut Vec<u8>) -> Result<CommitInfo, String> {
        let mut info = CommitInfo::default();
        let t0 = Instant::now();
        // Whether this batch needs a layout. The host's own flag stays up until
        // the end: a batch refused on the way leaves one due.
        let mut layout_dirty = std::mem::replace(&mut self.layout_dirty, true);
        let ops: Vec<Value> = serde_json::from_slice(ops_json).map_err(|e| e.to_string())?;
        let mut text_dirty: HashSet<i32> = HashSet::new();
        let mut touched: Vec<i32> = Vec::new();
        for op in &ops {
            let Some(arr) = op.as_array() else { continue };
            let code = arr.first().and_then(Value::as_str).unwrap_or("");
            let tag = arr.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
            if matches!(code, "c" | "k" | "r" | "m") {
                layout_dirty = true;
            }
            match code {
                "c" => {
                    let kind = Kind::of(arr.get(2).and_then(Value::as_str).unwrap_or("RCTView"));
                    let props = arr
                        .get(3)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    let text = props
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let vector = match (kind, props.get("vector")) {
                        (Kind::Vector, Some(v)) => vector::encode(v, &mut info.warnings),
                        _ => Vec::new(),
                    };
                    // Sent again after a refused batch the host had applied in part.
                    if let Some(old) = self.nodes.remove(&tag) {
                        if let Some(id) = old.taffy {
                            let _ = self.tree.remove(id);
                        }
                    }
                    if kind.is_touched() {
                        let flags = gesture_flags(&props);
                        let haptic = haptic_of(&props);
                        gesture::with(|g| {
                            g.set_node(tag, flags, kind == Kind::Scroll);
                            g.set_haptic(tag, haptic);
                        });
                    }
                    let taffy = if kind.is_layout() {
                        Some(
                            self.tree
                                .new_leaf_with_context(style_for(kind, &props), tag)
                                .map_err(|e| e.to_string())?,
                        )
                    } else {
                        None
                    };
                    self.nodes.insert(
                        tag,
                        Node {
                            kind,
                            props,
                            taffy,
                            children: Vec::new(),
                            text,
                            vector,
                        },
                    );
                    touched.push(tag);
                }
                "u" => {
                    let patch = arr
                        .get(2)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(node) = self.nodes.get_mut(&tag) {
                        if patch.contains_key("gestures") && node.kind.is_touched() {
                            let flags = gesture_flags(&patch);
                            let scroll = node.kind == Kind::Scroll;
                            gesture::with(|g| g.set_node(tag, flags, scroll));
                        }
                        if patch.contains_key("haptic") {
                            let haptic = haptic_of(&patch);
                            gesture::with(|g| g.set_haptic(tag, haptic));
                        }
                        if let Some(t) = patch.get("text").and_then(Value::as_str) {
                            node.text = t.to_owned();
                        }
                        if let (Kind::Vector, Some(v)) = (node.kind, patch.get("vector")) {
                            node.vector = vector::encode(v, &mut info.warnings);
                        }
                        // What the fitting passes (fit_contents, fit_tables)
                        // read from the props themselves: a cell's width, a
                        // span, `fit-content`, lays out again whatever the style.
                        if patch.keys().any(|key| FITTED_PROPS.contains(&key.as_str())) {
                            layout_dirty = true;
                        }
                        // A null takes the prop off: kept, it would read as a
                        // zero where an absent one is `auto` (`left`).
                        for (key, value) in patch {
                            if value.is_null() {
                                node.props.remove(&key);
                            } else {
                                node.props.insert(key, value);
                            }
                        }
                        if let Some(id) = node.taffy {
                            let mut style = style_for(node.kind, &node.props);
                            let current = self.tree.style(id).map_err(|e| e.to_string())?;
                            if self.root == Some(tag) {
                                // The root is as large as the viewport, whatever it says.
                                style.size = current.size;
                            }
                            // What only changes how the node is drawn leaves its
                            // style as it was: nothing to lay out again.
                            if *current != style {
                                self.tree.set_style(id, style).map_err(|e| e.to_string())?;
                                layout_dirty = true;
                            }
                        }
                        touched.push(tag);
                    }
                }
                "k" => {
                    let children: Vec<i32> = arr
                        .get(2)
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_i64)
                                .map(|n| n as i32)
                                .collect()
                        })
                        .unwrap_or_default();
                    for child in &children {
                        self.parent.insert(*child, tag);
                    }
                    gesture::with(|g| {
                        for child in &children {
                            g.set_parent(*child, tag);
                        }
                    });
                    let layout_children: Vec<NodeId> = children
                        .iter()
                        .filter_map(|c| self.nodes.get(c).and_then(|n| n.taffy))
                        .collect();
                    if let Some(node) = self.nodes.get_mut(&tag) {
                        node.children = children;
                        if matches!(node.kind, Kind::View | Kind::Scroll) {
                            if let Some(id) = node.taffy {
                                self.tree
                                    .set_children(id, &layout_children)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                        touched.push(tag);
                    }
                }
                "r" => self.root = Some(tag),
                // The platform's views are gone (Android recreated the
                // activity): forget what was mounted, so this commit creates,
                // styles and places every view of the tree again. Texts are
                // measured again — the new activity may have another density.
                "m" => {
                    self.mounted.clear();
                    self.mounted_root = None;
                    self.measure_cache.clear();
                    for node in self.nodes.values() {
                        if matches!(node.kind, Kind::Text | Kind::TextInput) {
                            if let Some(id) = node.taffy {
                                self.tree.mark_dirty(id).map_err(|e| e.to_string())?;
                            }
                        }
                    }
                    motion::with(|m| m.resend());
                }
                _ => {}
            }
        }
        let owners = self.owning_texts(&touched);
        text_dirty.extend(owners.iter().copied());
        for text in text_dirty {
            let (encoded, elements) = self.encode_text(text)?;
            if elements.is_empty() {
                self.elements.remove(&text);
            } else {
                self.elements.insert(text, elements);
            }
            if self.spans.get(&text) != Some(&encoded) {
                self.spans.insert(text, encoded);
                layout_dirty = true;
                if let Some(id) = self.nodes.get(&text).and_then(|n| n.taffy) {
                    self.tree.mark_dirty(id).map_err(|e| e.to_string())?;
                }
            }
        }
        info.parse_us = t0.elapsed().as_micros();

        let Some(root) = self.root else {
            return Ok(info);
        };
        let Some(root_id) = self.nodes.get(&root).and_then(|n| n.taffy) else {
            return Ok(info);
        };

        let t1 = Instant::now();
        let size = Size {
            width: Dimension::length(self.viewport.0),
            height: Dimension::length(self.viewport.1),
        };
        let root_style = self.tree.style(root_id).map_err(|e| e.to_string())?;
        if root_style.size != size {
            let mut style = root_style.clone();
            style.size = size;
            self.tree
                .set_style(root_id, style)
                .map_err(|e| e.to_string())?;
            layout_dirty = true;
        }
        info.laid_out = layout_dirty;
        if layout_dirty {
            self.check_depth(root_id)?;
            self.fit_contents()?;
            let inputs: HashSet<i32> = self
                .nodes
                .iter()
                .filter(|(_, n)| n.kind == Kind::TextInput)
                .map(|(t, _)| *t)
                .collect();
            info.measures = self.fit_tables(&inputs)?;
            let room = Size {
                width: AvailableSpace::Definite(self.viewport.0),
                height: AvailableSpace::Definite(self.viewport.1),
            };
            info.measures += self.lay_out(root_id, room, &inputs)?;
            info.layout_us = t1.elapsed().as_micros();
        }

        let t2 = Instant::now();
        // With the tree and its frames as they were, only the nodes this batch
        // touched can show anything new, and the texts holding a touched span:
        // a span's look goes out with its text.
        let mut stack = if layout_dirty {
            vec![root]
        } else {
            touched.into_iter().chain(owners).collect()
        };
        // Each node once: a node listed twice, or a cycle a bad batch made,
        // would otherwise be walked again and again.
        let mut reachable: Vec<i32> = Vec::new();
        let mut reachable_set: HashSet<i32> = HashSet::new();
        while let Some(tag) = stack.pop() {
            let Some(node) = self.nodes.get(&tag) else {
                continue;
            };
            if !reachable_set.insert(tag) {
                continue;
            }
            reachable.push(tag);
            if layout_dirty {
                stack.extend(node.children.iter().rev());
            }
        }
        let mut creates = Vec::new();
        let mut attrs = Vec::new();
        let mut kids = Vec::new();
        for &tag in &reachable {
            let Some(node) = self.nodes.get(&tag) else {
                continue;
            };
            if !node.kind.is_layout() {
                continue;
            }
            let Some(id) = node.taffy else { continue };
            let mounted = self.mounted.entry(tag).or_insert_with(|| {
                creates.push(OP_CREATE);
                put_i32(&mut creates, tag);
                creates.push(match node.kind {
                    Kind::Text => KIND_TEXT,
                    Kind::Scroll => KIND_SCROLL,
                    Kind::TextInput => KIND_INPUT,
                    Kind::Image => KIND_IMAGE,
                    Kind::Vector => KIND_VECTOR,
                    _ => KIND_VIEW,
                });
                Mounted {
                    frame: [f32::NAN; 4],
                    ..Mounted::default()
                }
            });
            let layout = self.tree.layout(id).map_err(|e| e.to_string())?;
            let (x, y) = shifted(&node.props, layout);
            let frame = [x, y, layout.size.width, layout.size.height];
            if frame != mounted.frame {
                attrs.push(OP_FRAME);
                put_i32(&mut attrs, tag);
                for v in frame {
                    put_f32(&mut attrs, v);
                }
                mounted.frame = frame;
            }
            let visual = visual_of(&node.props);
            if mounted.visual.as_ref() != Some(&visual) {
                // Before the look it goes with: the view draws both at once.
                let had = mounted
                    .visual
                    .as_ref()
                    .is_some_and(|v| v.gradient.is_some());
                if had || visual.gradient.is_some() {
                    attrs.push(OP_GRADIENT);
                    put_i32(&mut attrs, tag);
                    let g = visual.gradient.clone().unwrap_or_default();
                    put_f32(&mut attrs, g.angle);
                    attrs.push(g.corner.0 as u8);
                    attrs.push(g.corner.1 as u8);
                    put_i32(&mut attrs, g.stops.len() as i32);
                    for (argb, at) in g.stops {
                        put_i32(&mut attrs, argb);
                        put_f32(&mut attrs, at);
                    }
                }
                attrs.push(OP_VIEW_STYLE);
                put_i32(&mut attrs, tag);
                put_i32(&mut attrs, visual.background.unwrap_or(0));
                put_i32(&mut attrs, visual.border_color.unwrap_or(0));
                for width in visual.border {
                    put_f32(&mut attrs, width);
                }
                put_f32(&mut attrs, visual.radius);
                put_f32(&mut attrs, visual.opacity);
                mounted.visual = Some(visual);
            }
            // Sent once a view has any, and whenever they change after that.
            let effects = effects_of(&node.props);
            let first_and_none = mounted.effects.is_none() && effects == Effects::default();
            if !first_and_none && mounted.effects.as_ref() != Some(&effects) {
                attrs.push(OP_EFFECTS);
                put_i32(&mut attrs, tag);
                for v in [
                    effects.shadow_x,
                    effects.shadow_y,
                    effects.shadow_blur,
                    effects.shadow_spread,
                ] {
                    put_f32(&mut attrs, v);
                }
                put_i32(&mut attrs, effects.shadow_color);
                put_f32(&mut attrs, effects.backdrop_blur);
                attrs.push(u8::from(effects.clip));
                mounted.effects = Some(effects);
            }
            for (op, name, sent) in [
                (OP_SEMANTICS, "semantics", &mut mounted.semantics),
                (OP_FINISH, "finish", &mut mounted.finish),
                (OP_STACK, "stack", &mut mounted.stack),
            ] {
                let value = node.props.get(name).filter(|s| !s.is_null());
                if value != sent.as_ref() {
                    let encoded = value.map_or_else(|| "{}".to_owned(), Value::to_string);
                    attrs.push(op);
                    put_i32(&mut attrs, tag);
                    put_i32(&mut attrs, encoded.len() as i32);
                    attrs.extend_from_slice(encoded.as_bytes());
                    *sent = value.cloned();
                }
            }
            if node.kind == Kind::Vector {
                if node.vector != mounted.text {
                    attrs.push(OP_VECTOR);
                    put_i32(&mut attrs, tag);
                    put_i32(&mut attrs, node.vector.len() as i32);
                    attrs.extend_from_slice(&node.vector);
                    mounted.text = node.vector.clone();
                }
            } else if node.kind == Kind::Image {
                let encoded = encode_image(&node.props);
                if encoded != mounted.text {
                    attrs.push(OP_IMAGE);
                    put_i32(&mut attrs, tag);
                    put_i32(&mut attrs, encoded.len() as i32);
                    attrs.extend_from_slice(&encoded);
                    mounted.text = encoded;
                }
            } else if node.kind == Kind::TextInput {
                let encoded = encode_input(&node.props, layout);
                if encoded != mounted.text {
                    attrs.push(OP_INPUT);
                    put_i32(&mut attrs, tag);
                    put_i32(&mut attrs, encoded.len() as i32);
                    attrs.extend_from_slice(&encoded);
                    mounted.text = encoded;
                }
            } else if node.kind == Kind::Text {
                let encoded =
                    encode_text_box(self.spans.get(&tag).map_or(&[], Vec::as_slice), layout);
                if encoded != mounted.text {
                    attrs.push(OP_TEXT);
                    put_i32(&mut attrs, tag);
                    put_i32(&mut attrs, encoded.len() as i32);
                    attrs.extend_from_slice(&encoded);
                    mounted.text = encoded;
                }
                let elements = self.elements.get(&tag).map_or("", String::as_str);
                if elements != mounted.elements {
                    let said = if elements.is_empty() { "[]" } else { elements };
                    attrs.push(OP_RUNS);
                    put_i32(&mut attrs, tag);
                    put_i32(&mut attrs, said.len() as i32);
                    attrs.extend_from_slice(said.as_bytes());
                    mounted.elements = elements.to_owned();
                }
            } else {
                let layout_children: Vec<i32> = node
                    .children
                    .iter()
                    .copied()
                    .filter(|c| {
                        self.nodes
                            .get(c)
                            .map(|n| n.kind.is_layout())
                            .unwrap_or(false)
                    })
                    .collect();
                if layout_children != mounted.children {
                    kids.push(OP_CHILDREN);
                    put_i32(&mut kids, tag);
                    put_i32(&mut kids, layout_children.len() as i32);
                    for c in &layout_children {
                        put_i32(&mut kids, *c);
                    }
                    mounted.children = layout_children;
                }
            }
        }
        out.extend_from_slice(&creates);
        out.extend_from_slice(&attrs);
        out.extend_from_slice(&kids);
        if self.mounted_root != Some(root) {
            out.push(OP_ROOT);
            put_i32(out, root);
            self.mounted_root = Some(root);
        }
        // Drop what is no longer reachable: the views, the taffy nodes, the tags.
        let gone: Vec<i32> = self
            .nodes
            .keys()
            .copied()
            .filter(|t| layout_dirty && !reachable_set.contains(t))
            .collect();
        for tag in gone {
            if let Some(node) = self.nodes.remove(&tag) {
                if let Some(id) = node.taffy {
                    let _ = self.tree.remove(id);
                }
            }
            if self.mounted.remove(&tag).is_some() {
                out.push(OP_DELETE);
                put_i32(out, tag);
            }
            self.parent.remove(&tag);
            self.spans.remove(&tag);
            self.elements.remove(&tag);
            gesture::with(|g| g.remove(tag));
            motion::with(|m| m.forget_view(tag));
            info.deleted.push(tag);
        }
        info.nodes = self.nodes.len();
        info.diff_us = t2.elapsed().as_micros();
        self.layout_dirty = false;
        Ok(info)
    }
}

// ---------------------------------------------------------------- C ABI

thread_local! {
    static HOST: RefCell<Host> = RefCell::new(Host::default());
}

#[repr(C)]
pub struct OrbitBuf {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl OrbitBuf {
    fn from_vec(mut v: Vec<u8>) -> OrbitBuf {
        let buf = OrbitBuf {
            ptr: v.as_mut_ptr(),
            len: v.len(),
            cap: v.capacity(),
        };
        std::mem::forget(v);
        buf
    }
}

/// Run an exported function's body. A panic must not unwind into the C++
/// caller (that aborts the app): it becomes `fallback()` instead. This covers
/// panics only — a stack overflow is not one, which is what `MAX_DEPTH` is for.
fn guarded<T>(fallback: impl FnOnce() -> T, body: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or_else(|_| fallback())
}

/// `len` items at `ptr`, or none when there are none (a null pointer included).
///
/// # Safety
/// When `len > 0`, `ptr` must point to `len` readable items.
unsafe fn items<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    }
}

/// # Safety
/// `buf` must come from this library and be freed once.
#[no_mangle]
pub unsafe extern "C" fn orbit_buf_free(buf: OrbitBuf) {
    if !buf.ptr.is_null() {
        guarded(
            || (),
            || drop(Vec::from_raw_parts(buf.ptr, buf.len, buf.cap)),
        );
    }
}

#[no_mangle]
pub extern "C" fn orbit_set_measure(measure: MeasureFn) {
    guarded(|| (), || HOST.with(|h| h.borrow_mut().set_measure(measure)));
}

#[no_mangle]
pub extern "C" fn orbit_set_viewport(width: f32, height: f32) {
    guarded(
        || (),
        || HOST.with(|h| h.borrow_mut().set_viewport(width, height)),
    );
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".to_owned())
}

fn info_json(info: &CommitInfo, ops_bytes: usize) -> String {
    serde_json::json!({
        "deleted": info.deleted,
        "parseUs": info.parse_us as u64,
        "layoutUs": info.layout_us as u64,
        "diffUs": info.diff_us as u64,
        "measures": info.measures,
        "nodes": info.nodes,
        "laidOut": info.laid_out,
        "opsBytes": ops_bytes,
        "warnings": info.warnings,
    })
    .to_string()
}

/// A touch from the UI thread (see `gesture::Gestures::touch`); `out`
/// receives the commands.
///
/// # Safety
/// `out` must be valid.
#[no_mangle]
pub unsafe extern "C" fn orbit_touch(
    action: u8,
    x: f32,
    y: f32,
    now_ns: i64,
    hit: i32,
    out: *mut OrbitBuf,
) {
    let commands = guarded(Vec::new, || {
        let mut commands = Vec::new();
        gesture::with(|g| g.touch(action, x, y, now_ns, hit, &mut commands));
        commands
    });
    *out = OrbitBuf::from_vec(commands);
}

/// Every vsync on the UI thread: long presses and delayed feedback.
///
/// # Safety
/// `out` must be valid.
#[no_mangle]
pub unsafe extern "C" fn orbit_gesture_tick(now_ns: i64, out: *mut OrbitBuf) {
    let commands = guarded(Vec::new, || {
        let mut commands = Vec::new();
        gesture::with(|g| g.tick(now_ns, &mut commands));
        commands
    });
    *out = OrbitBuf::from_vec(commands);
}

/// The frames of a JSON array of tags, as a JSON array of `[x, y, w, h]` or
/// null (see `Host::frames`). Returns 0, 1 with `{"error": …}`, or 2 when it
/// panicked.
///
/// # Safety
/// `tags` must point to `len` readable bytes; `out` must be valid.
#[no_mangle]
pub unsafe extern "C" fn orbit_layout(tags: *const u8, len: usize, out: *mut OrbitBuf) -> i32 {
    let input = items(tags, len);
    let result = std::panic::catch_unwind(|| match serde_json::from_slice::<Vec<i32>>(input) {
        Ok(tags) => (
            0,
            serde_json::to_string(&HOST.with(|h| h.borrow().frames(&tags)))
                .unwrap_or_else(|_| "[]".to_owned()),
        ),
        Err(e) => (1, serde_json::json!({ "error": e.to_string() }).to_string()),
    });
    let (code, json) = result.unwrap_or_else(|p| {
        (
            2,
            serde_json::json!({ "error": panic_message(p) }).to_string(),
        )
    });
    *out = OrbitBuf::from_vec(json.into_bytes());
    code
}

/// Commit a JSON batch. `mount_ops` receives the binary mount operations,
/// `info` a JSON object (or `{"error": …}`). Returns 0 on success.
///
/// # Safety
/// `ops` must point to `len` readable bytes; both out-pointers must be valid.
#[no_mangle]
pub unsafe extern "C" fn orbit_commit(
    ops: *const u8,
    len: usize,
    mount_ops: *mut OrbitBuf,
    info: *mut OrbitBuf,
) -> i32 {
    let input = items(ops, len);
    let result = std::panic::catch_unwind(|| {
        HOST.with(|h| {
            let mut out = Vec::new();
            let info = h.borrow_mut().commit(input, &mut out)?;
            Ok::<_, String>((out, info))
        })
    });
    let (code, ops_out, info_out) = match result {
        Ok(Ok((out, i))) => {
            let json = info_json(&i, out.len());
            (0, out, json)
        }
        Ok(Err(e)) => (1, Vec::new(), serde_json::json!({ "error": e }).to_string()),
        Err(p) => (
            2,
            Vec::new(),
            serde_json::json!({ "error": panic_message(p) }).to_string(),
        ),
    };
    *mount_ops = OrbitBuf::from_vec(ops_out);
    *info = OrbitBuf::from_vec(info_out.into_bytes());
    code
}

#[no_mangle]
pub extern "C" fn orbit_motion_value(tag: i32, initial: f64) {
    guarded(|| (), || motion::with(|m| m.value(tag, initial)));
}

/// # Safety
/// `from` and `to` must point to `len` readable f64s.
#[no_mangle]
pub unsafe extern "C" fn orbit_motion_interpolate(
    tag: i32,
    input: i32,
    from: *const f64,
    to: *const f64,
    len: usize,
) {
    let from = items(from, len).to_vec();
    let to = items(to, len).to_vec();
    guarded(
        || (),
        || motion::with(|m| m.interpolation(tag, input, from, to)),
    );
}

#[no_mangle]
pub extern "C" fn orbit_motion_set(tag: i32, value: f64) {
    guarded(|| (), || motion::with(|m| m.set(tag, value)));
}

#[no_mangle]
pub extern "C" fn orbit_motion_stop(tag: i32) {
    guarded(|| (), || motion::with(|m| m.stop(tag)));
}

/// # Safety
/// `frames` must point to `len` readable f64s.
#[no_mangle]
pub unsafe extern "C" fn orbit_motion_frames(
    tag: i32,
    frames: *const f64,
    len: usize,
    to: f64,
    looping: bool,
) {
    let frames = items(frames, len).to_vec();
    guarded(
        || (),
        || motion::with(|m| m.frames(tag, frames, to, looping)),
    );
}

#[no_mangle]
pub extern "C" fn orbit_motion_spring(tag: i32, to: f64, stiffness: f64, damping: f64, mass: f64) {
    guarded(
        || (),
        || motion::with(|m| m.spring(tag, to, stiffness, damping, mass)),
    );
}

#[no_mangle]
pub extern "C" fn orbit_motion_dispose(tag: i32) {
    guarded(|| (), || motion::with(|m| m.dispose(tag)));
}

#[no_mangle]
pub extern "C" fn orbit_motion_bind(view: i32, prop: u8, node: i32) {
    guarded(|| (), || motion::with(|m| m.bind(view, prop, node)));
}

#[no_mangle]
pub extern "C" fn orbit_motion_bind_scroll(scroll_view: i32, value: i32) {
    guarded(
        || (),
        || motion::with(|m| m.bind_scroll(scroll_view, value)),
    );
}

/// Advance every animation to `now_ns` (UI thread). `scroll_tags`/`scroll_y`
/// carry `count` scroll offsets in dp. `out` receives 9-byte records
/// (i32 view, u8 prop, f32 value). Returns 1 while an animation is running.
///
/// # Safety
/// The input pointers must hold `count` items; `out` must be valid.
#[no_mangle]
pub unsafe extern "C" fn orbit_motion_tick(
    now_ns: i64,
    scroll_tags: *const i32,
    scroll_y: *const f32,
    count: usize,
    out: *mut OrbitBuf,
) -> i32 {
    let tags = items(scroll_tags, count);
    let ys = items(scroll_y, count);
    let scrolls: Vec<(i32, f32)> = tags.iter().copied().zip(ys.iter().copied()).collect();
    let (active, buf) = guarded(
        || (false, Vec::new()),
        || {
            let mut buf = Vec::new();
            let active = motion::with(|m| m.tick(now_ns, &scrolls, &mut buf));
            (active, buf)
        },
    );
    *out = OrbitBuf::from_vec(buf);
    i32::from(active)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The op codes of a mount buffer, in order.
    fn codes(buf: &[u8]) -> Vec<u8> {
        let i32_at =
            |i: usize| i32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
        let mut out = Vec::new();
        let mut i = 0;
        while i < buf.len() {
            let code = buf[i];
            out.push(code);
            i += 5; // code + tag
            i += match code {
                OP_CREATE => 1,
                OP_DELETE | OP_ROOT => 0,
                OP_CHILDREN => 4 + 4 * i32_at(i),
                OP_FRAME => 16,
                OP_VIEW_STYLE => 32,
                OP_EFFECTS => 25,
                OP_GRADIENT => 4 + 2 + 4 + 8 * i32_at(i + 6),
                OP_TEXT | OP_INPUT | OP_IMAGE | OP_VECTOR | OP_SEMANTICS | OP_FINISH | OP_RUNS => {
                    4 + i32_at(i)
                }
                _ => panic!("unknown op {code}"),
            };
        }
        out
    }

    /// The payloads of a mount buffer's text ops, in order.
    fn text_payloads(buf: &[u8]) -> Vec<Vec<u8>> {
        let i32_at =
            |i: usize| i32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
        let mut out = Vec::new();
        let mut i = 0;
        for code in codes(buf) {
            i += 5;
            let len = match code {
                OP_CREATE => 1,
                OP_DELETE | OP_ROOT => 0,
                OP_CHILDREN => 4 + 4 * i32_at(i),
                OP_FRAME => 16,
                OP_VIEW_STYLE => 32,
                OP_EFFECTS => 25,
                OP_GRADIENT => 4 + 2 + 4 + 8 * i32_at(i + 6),
                _ => 4 + i32_at(i),
            };
            if code == OP_TEXT {
                out.push(buf[i + 4..i + len].to_vec());
            }
            i += len;
        }
        out
    }

    fn commit(host: &mut Host, ops: &str) -> (Vec<u8>, CommitInfo) {
        let mut out = Vec::new();
        let info = host.commit(ops.as_bytes(), &mut out).expect("commit");
        (out, info)
    }

    #[test]
    fn mounts_lays_out_and_patches_only_what_changed() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{"padding":10}],["c",3,"RCTView",{"flexDirection":"row","height":20,"backgroundColor":-16776961}],
                ["c",5,"RCTText",{"fontSize":12}],["c",7,"RCTRawText",{"text":"hello"}],
                ["k",5,[7]],["k",3,[5]],["k",1,[3]],["r",1]]"#,
        );
        let first = codes(&first);
        assert_eq!(first.iter().filter(|c| **c == OP_CREATE).count(), 3);
        assert_eq!(first.last(), Some(&OP_ROOT));
        let row = host.tree.layout(host.nodes[&3].taffy.unwrap()).unwrap();
        assert_eq!(
            (
                row.location.x,
                row.location.y,
                row.size.width,
                row.size.height
            ),
            (10.0, 10.0, 280.0, 20.0)
        );

        // Only the raw text changes: one TEXT op for its Text node (and its new frame).
        let (second, info) = commit(&mut host, r#"[["u",7,{"text":"hello world"}]]"#);
        assert_eq!(codes(&second), vec![OP_FRAME, OP_TEXT]);
        assert!(info.deleted.is_empty());

        // Nothing changed: nothing to mount.
        let (third, _) = commit(&mut host, "[]");
        assert!(third.is_empty());
    }

    #[test]
    fn a_text_field_is_a_measured_leaf_with_its_props_and_padding() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{"flexDirection":"row","alignItems":"center"}],
                ["c",3,"OrbitTextInput",{"padding":12,"fontSize":16,"placeholder":"Message","text":"","textVersion":0}],
                ["k",1,[3]],["r",1]]"#,
        );
        assert!(codes(&first).contains(&OP_INPUT));
        let field = host.tree.layout(host.nodes[&3].taffy.unwrap()).unwrap();
        // No width from its box in a row: the default; height: one line + padding.
        assert_eq!(field.size.width, DEFAULT_INPUT_WIDTH + 24.0);
        assert_eq!(field.size.height, 16.0 + 24.0);
        let json = String::from_utf8_lossy(&first);
        assert!(
            json.contains(r#""padding":[12.0,12.0,12.0,12.0]"#),
            "{json}"
        );
        assert!(json.contains(r#""placeholder":"Message""#), "{json}");

        // The app clears the field: one INPUT op, nothing else.
        let (second, _) = commit(&mut host, r#"[["u",3,{"text":"","textVersion":1}]]"#);
        assert_eq!(codes(&second), vec![OP_INPUT]);
    }

    #[test]
    fn grid_lays_out_as_css() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        // Each grid sits under the root, which fills the viewport: the grid
        // takes its content's height, as a block does.
        // nebula's Alert with an icon: `grid-cols-[auto_1fr] gap-x-2
        // gap-y-0.5`, the icon `row-span-2`, the title `col-start-2`, the
        // description placed by the grid.
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",5,"RCTView",{"display":"grid","gridTemplateColumns":"[\"auto\",\"1fr\"]","columnGap":8,"rowGap":2}],
                ["c",2,"RCTView",{"width":16,"height":16,"gridRowStart":"span 2","gridRowEnd":"span 2"}],
                ["c",3,"RCTView",{"height":20,"gridColumnStart":2,"gridColumnEnd":"auto"}],
                ["c",4,"RCTView",{"height":40}],
                ["k",5,[2,3,4]],["k",1,[5]],["r",1]]"#,
        );
        let at = |host: &Host, tag: i32| {
            let l = host.tree.layout(host.nodes[&tag].taffy.unwrap()).unwrap();
            (l.location.x, l.location.y, l.size.width, l.size.height)
        };
        assert_eq!(at(&host, 2), (0.0, 0.0, 16.0, 16.0));
        assert_eq!(at(&host, 3), (24.0, 0.0, 276.0, 20.0));
        assert_eq!(at(&host, 4), (24.0, 22.0, 276.0, 40.0));
        assert_eq!(at(&host, 5).3, 62.0);

        // `grid-cols-3`, an item `col-span-2`, `justify-self-end` on a sized one.
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",5,"RCTView",{"display":"grid","gridTemplateColumns":"[{\"repeat\":3,\"tracks\":[{\"min\":0,\"max\":\"1fr\"}]}]"}],
                ["c",2,"RCTView",{"height":10,"gridColumnStart":"span 2","gridColumnEnd":"span 2"}],
                ["c",3,"RCTView",{"height":10,"width":40,"justifySelf":"end"}],
                ["c",4,"RCTView",{"height":10,"gridColumnStart":-2,"gridColumnEnd":-1}],
                ["k",5,[2,3,4]],["k",1,[5]],["r",1]]"#,
        );
        assert_eq!(at(&host, 2), (0.0, 0.0, 200.0, 10.0));
        assert_eq!(at(&host, 3), (260.0, 0.0, 40.0, 10.0));
        assert_eq!(at(&host, 4), (200.0, 10.0, 100.0, 10.0));

        // `repeat(auto-fit, minmax(100px, 1fr))`: three tracks fit, the
        // empty one collapses and the two items share the width; with
        // `auto-fill` it stays.
        for (count, width) in [("auto-fit", 150.0), ("auto-fill", 100.0)] {
            let mut host = Host::default();
            host.set_viewport(300.0, 600.0);
            commit(
                &mut host,
                &format!(
                    r#"[["c",1,"RCTView",{{}}],["c",5,"RCTView",{{"display":"grid","gridTemplateColumns":"[{{\"repeat\":\"{count}\",\"tracks\":[{{\"min\":100,\"max\":\"1fr\"}}]}}]"}}],
                    ["c",2,"RCTView",{{"height":10}}],["c",3,"RCTView",{{"height":10}}],
                    ["k",5,[2,3]],["k",1,[5]],["r",1]]"#
                ),
            );
            assert_eq!(at(&host, 3), (width, 0.0, width, 10.0), "{count}");
        }

        // `grid-flow-row-dense`: the third item fills the hole the second
        // (two columns wide) left at the end of the first row.
        for (flow, third) in [("row dense", (200.0, 0.0)), ("row", (200.0, 10.0))] {
            let mut host = Host::default();
            host.set_viewport(300.0, 600.0);
            commit(
                &mut host,
                &format!(
                    r#"[["c",1,"RCTView",{{}}],["c",5,"RCTView",{{"display":"grid","gridAutoFlow":"{flow}","gridTemplateColumns":"[{{\"repeat\":3,\"tracks\":[{{\"min\":0,\"max\":\"1fr\"}}]}}]"}}],
                    ["c",2,"RCTView",{{"height":10,"gridColumnStart":"span 2","gridColumnEnd":"span 2"}}],
                    ["c",3,"RCTView",{{"height":10,"gridColumnStart":"span 2","gridColumnEnd":"span 2"}}],
                    ["c",4,"RCTView",{{"height":10}}],
                    ["k",5,[2,3,4]],["k",1,[5]],["r",1]]"#
                ),
            );
            let (x, y, _, _) = at(&host, 4);
            assert_eq!((x, y), third, "{flow}");
        }

        // `fit-content(50px)`, `fit-content(100px)`, `max-content` and
        // `min-content` tracks around a wrapping row of two 40 px boxes
        // (min-content 40, max-content 80): the first clamps it to 50, the
        // second keeps its 80, which a fixed 100 px track would not.
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let wrap = |tag: i32| {
            format!(
                r#"["c",{tag},"RCTView",{{"flexDirection":"row","flexWrap":"wrap"}}],["c",{a},"RCTView",{{"width":40,"height":10}}],["c",{b},"RCTView",{{"width":40,"height":10}}],["k",{tag},[{a},{b}]]"#,
                a = tag * 10,
                b = tag * 10 + 1
            )
        };
        commit(
            &mut host,
            &format!(
                r#"[["c",1,"RCTView",{{}}],["c",5,"RCTView",{{"display":"grid","gridTemplateColumns":"[{{\"fit\":50}},{{\"fit\":100}},\"max-content\",\"min-content\",\"1fr\"]"}}],
                {},{},{},{},["c",4,"RCTView",{{"height":10}}],
                ["k",5,[2,7,3,6,4]],["k",1,[5]],["r",1]]"#,
                wrap(2),
                wrap(7),
                wrap(3),
                wrap(6)
            ),
        );
        assert_eq!(at(&host, 2).2, 50.0);
        assert_eq!(at(&host, 7).2, 80.0);
        assert_eq!(at(&host, 3).2, 80.0);
        assert_eq!(at(&host, 6).2, 40.0);
        assert_eq!(at(&host, 4), (250.0, 0.0, 50.0, 10.0));

        // A list the host cannot read leaves an implicit grid: one column.
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",5,"RCTView",{"display":"grid","gridTemplateColumns":"not json","gridAutoRows":"[\"min-content\"]"}],
                ["c",2,"RCTView",{"height":10}],["c",3,"RCTView",{"height":10}],
                ["k",5,[2,3]],["k",1,[5]],["r",1]]"#,
        );
        assert_eq!(at(&host, 3), (0.0, 10.0, 300.0, 10.0));
    }

    /// A view, a text, `spans` spans each inside the last, and a raw text
    /// "deep" in the innermost one.
    fn nested_spans(spans: i32) -> String {
        let mut ops = vec![r#"["c",1,"RCTView",{}],["c",2,"RCTText",{}]"#.to_owned()];
        for tag in 10..10 + spans {
            ops.push(format!(r#"["c",{tag},"RCTVirtualText",{{}}]"#));
        }
        ops.push(r#"["c",5,"RCTRawText",{"text":"deep"}]"#.to_owned());
        ops.push(r#"["k",2,[10]]"#.to_owned());
        for tag in 10..9 + spans {
            ops.push(format!(r#"["k",{tag},[{}]]"#, tag + 1));
        }
        ops.push(format!(r#"["k",{},[5]],["k",1,[2]],["r",1]"#, 9 + spans));
        format!("[{}]", ops.join(","))
    }

    #[test]
    fn text_spans_nested_past_the_depth_limit_are_refused() {
        let below = MAX_DEPTH as i32 - 1;
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(&mut host, &nested_spans(below));
        assert!(host.spans[&2].windows(4).any(|w| w == b"deep"));
        let error = Host::default()
            .commit(nested_spans(below + 1).as_bytes(), &mut Vec::new())
            .unwrap_err();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
        // On a small stack, and in time linear in the spans: 3000 levels
        // overflowed it before, and finding each span's text walked up the
        // whole chain once per span.
        let json = nested_spans(30_000);
        let (error, took) = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(move || {
                let start = Instant::now();
                let error = Host::default()
                    .commit(json.as_bytes(), &mut Vec::new())
                    .unwrap_err();
                (error, start.elapsed())
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
        assert!(took.as_secs_f64() < 5.0, "30000 spans took {took:?}");
    }

    #[test]
    fn text_spans_round_a_cycle_are_refused() {
        // A text, 6 inside it, 7 inside 6, and 7 lists 6 again.
        let ops = r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{}],["c",6,"RCTVirtualText",{}],["c",7,"RCTVirtualText",{}],["k",3,[6]],["k",6,[7]],["k",7,[6]],["k",1,[3]],["r",1]]"#;
        let error = Host::default()
            .commit(ops.as_bytes(), &mut Vec::new())
            .unwrap_err();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
        // A span listing its own text.
        let ops = r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{}],["c",6,"RCTVirtualText",{}],["k",3,[6]],["k",6,[3]],["k",1,[3]],["r",1]]"#;
        let error = Host::default()
            .commit(ops.as_bytes(), &mut Vec::new())
            .unwrap_err();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
    }

    /// A header (3) over a body (5), each holding a text.
    const SCREEN: &str = r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"height":64}],["c",5,"RCTView",{"height":100}],["c",7,"RCTText",{}],["c",9,"RCTRawText",{"text":"title"}],["k",7,[9]],["k",3,[7]],["k",1,[3,5]],["r",1]]"#;

    #[test]
    fn a_draw_only_prop_redraws_its_node_without_a_layout() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (_, info) = commit(&mut host, SCREEN);
        assert!(info.laid_out);
        for patch in [
            r##"{"backgroundColor":-65536}"##,
            r#"{"borderColor":-65536}"#,
            r#"{"borderRadius":8}"#,
            r#"{"opacity":0.5}"#,
        ] {
            // The header, a text, and the root, whose size is the viewport's.
            for tag in [3, 7, 1] {
                let (out, info) = commit(&mut host, &format!(r#"[["u",{tag},{patch}]]"#));
                assert!(!info.laid_out, "{tag} {patch}");
                assert_eq!((info.layout_us, info.measures), (0, 0));
                assert_eq!(codes(&out), [OP_VIEW_STYLE], "{tag} {patch}");
                assert!(info.deleted.is_empty());
                assert_eq!(info.nodes, 5);
            }
        }
        // The same value again: nothing to say.
        let (out, _) = commit(&mut host, r#"[["u",3,{"opacity":0.5}]]"#);
        assert!(out.is_empty());
    }

    #[test]
    fn a_layout_only_prop_moves_frames_and_rebuilds_nothing() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(&mut host, SCREEN);
        let (out, info) = commit(&mut host, r#"[["u",3,{"height":100}]]"#);
        assert!(info.laid_out);
        // The header's own frame and the body's, moved down: no view made.
        assert_eq!(codes(&out), [OP_FRAME, OP_FRAME]);
        assert_eq!(info.measures, 0, "the text is not measured again");
        assert_eq!(host.frames(&[5])[0], Some([0.0, 100.0, 300.0, 100.0]));
    }

    #[test]
    fn what_a_layout_reads_still_runs_one() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(&mut host, SCREEN);
        for ops in [
            r#"[["u",9,{"text":"longer title"}]]"#,
            r#"[["u",7,{"fontSize":30}]]"#,
            r#"[["c",11,"RCTView",{}],["k",5,[11]]]"#,
            r#"[["k",5,[]]]"#,
            r#"[["m",0]]"#,
        ] {
            assert!(commit(&mut host, ops).1.laid_out, "{ops}");
            assert!(!commit(&mut host, "[]").1.laid_out, "after {ops}");
        }
        host.set_viewport(200.0, 600.0);
        assert!(commit(&mut host, "[]").1.laid_out);
        assert_eq!(host.frames(&[5])[0].map(|f| f[2]), Some(200.0));
    }

    #[test]
    fn a_refused_batch_leaves_a_layout_due() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(&mut host, SCREEN);
        // Applied up to the span that lists its own text, then refused.
        let refused = r#"[["u",3,{"height":100,"opacity":0.5}],["c",13,"RCTVirtualText",{}],["k",7,[13]],["k",13,[7]]]"#;
        assert!(host.commit(refused.as_bytes(), &mut Vec::new()).is_err());
        let (out, info) = commit(&mut host, r#"[["k",7,[9]]]"#);
        assert!(info.laid_out);
        assert!(codes(&out).contains(&OP_VIEW_STYLE));
        assert_eq!(host.frames(&[5])[0].map(|f| f[1]), Some(100.0));
    }

    #[test]
    fn a_prop_taken_off_is_absent_again() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"position":"absolute","left":10,"right":0,"width":50,"columnGap":8,"gap":5}],["k",1,[3]],["r",1]]"#,
        );
        assert_eq!(host.frames(&[3])[0].map(|f| f[0]), Some(10.0));
        // Without a left, the right side places it.
        commit(&mut host, r#"[["u",3,{"left":null,"columnGap":null}]]"#);
        assert_eq!(host.frames(&[3])[0].map(|f| f[0]), Some(250.0));
        let style = style_of(&host.nodes[&3].props);
        assert_eq!(style.gap.width, LengthPercentage::length(5.0));
    }

    #[test]
    fn a_node_listed_twice_is_walked_once() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        // Each text lists the next one twice: 2^40 paths, 40 nodes.
        let mut ops = vec![r#"["c",1,"RCTView",{}],["c",2,"RCTText",{}]"#.to_owned()];
        for tag in 10..50 {
            ops.push(format!(r#"["c",{tag},"RCTVirtualText",{{}}]"#));
            ops.push(format!(r#"["k",{tag},[{0},{0}]]"#, tag + 1));
        }
        ops.push(
            r#"["c",50,"RCTRawText",{"text":"x"}],["k",2,[10]],["k",1,[2]],["r",1]"#.to_owned(),
        );
        let started = Instant::now();
        let mut out = Vec::new();
        let _ = host.commit(format!("[{}]", ops.join(",")).as_bytes(), &mut out);
        assert!(started.elapsed().as_secs() < 2);
    }

    #[test]
    fn a_number_that_is_not_finite_is_not_a_value() {
        assert_eq!(num(&serde_json::json!("inf")), None);
        assert_eq!(num(&serde_json::json!("NaN")), None);
        assert_eq!(num(&serde_json::json!(1e39)), None);
        assert_eq!(num(&serde_json::json!("12px")), Some(12.0));
    }

    #[test]
    fn a_percentage_that_is_not_finite_is_the_default() {
        for p in ["inf%", "-inf%", "NaN%", "1e39%"] {
            let v = serde_json::json!(p);
            assert_eq!(dimension(&v), Dimension::auto(), "{p}");
            assert_eq!(length_percentage(&v), LengthPercentage::length(0.0), "{p}");
            assert_eq!(
                length_percentage_auto(&v),
                LengthPercentageAuto::length(0.0),
                "{p}"
            );
            assert_eq!(size_bound(&v), LengthPercentageAuto::auto(), "{p}");
        }
        let half = serde_json::json!("50%");
        assert_eq!(dimension(&half), Dimension::percent(0.5));
        assert_eq!(length_percentage(&half), LengthPercentage::percent(0.5));
        assert_eq!(size_bound(&half), LengthPercentageAuto::percent(0.5));
    }

    #[test]
    fn a_field_measures_at_most_a_thousand_rows() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        // 1e300 overflowed the sample's allocation (a panic, the commit
        // failed); 1e9 aborted the process out of memory.
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],
                ["c",3,"OrbitTextInput",{"multiline":true,"rows":1e300}],
                ["c",4,"OrbitTextInput",{"multiline":true,"rows":1e9}],
                ["k",1,[3,4]],["r",1]]"#,
        );
        // 1e300 is past f32: not a number, so the default single row.
        assert!(host.spans[&3].ends_with(b"Mg") && !host.spans[&3].contains(&b'\n'));
        let sample = "Mg\n".repeat(999) + "Mg";
        assert!(host.spans[&4].ends_with(sample.as_bytes()));
    }

    #[test]
    fn a_field_sized_by_its_content_grows_with_its_lines() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{"alignItems":"flex-start"}],
                ["c",3,"OrbitTextInput",{"multiline":true,"rows":1,"fieldSizing":"content","maxHeight":40,"fontSize":16}],
                ["k",1,[3]],["r",1]]"#,
        );
        let height = |host: &Host| {
            host.tree
                .layout(host.nodes[&3].taffy.unwrap())
                .unwrap()
                .size
                .height
        };
        assert_eq!(height(&host), 16.0);
        // Desktop fallback measure: 16 dp a line, whatever the line count — so
        // what this checks is that the measured text changes, and max-h caps it.
        commit(&mut host, r#"[["u",3,{"measureText":"un\ndeux"}]]"#);
        assert!(host.spans[&3].ends_with(b"un\ndeux"));
        commit(&mut host, r#"[["u",3,{"maxHeight":8}]]"#);
        assert_eq!(height(&host), 8.0);
    }

    #[test]
    fn a_text_is_sent_with_the_insets_of_its_box() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let insets = |buf: &[u8]| -> Vec<f32> {
            let at = buf
                .windows(5)
                .position(|w| w[0] == OP_TEXT && w[1..5] == 3i32.to_le_bytes())
                .expect("text op")
                + 9;
            buf[at..at + 16]
                .chunks(4)
                .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                .collect()
        };
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],
                ["c",3,"RCTText",{"paddingHorizontal":20,"paddingTop":4,"borderLeftWidth":2}],
                ["c",5,"RCTRawText",{"text":"hello"}],["k",3,[5]],["k",1,[3]],["r",1]]"#,
        );
        assert_eq!(insets(&first), vec![22.0, 4.0, 20.0, 0.0]);
        // The same text, moved inside its box.
        let (second, _) = commit(&mut host, r#"[["u",3,{"paddingTop":8}]]"#);
        assert_eq!(insets(&second), vec![22.0, 8.0, 20.0, 0.0]);
    }

    #[test]
    fn a_text_with_nothing_in_it_takes_no_line() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let height = |host: &Host| host.frames(&[3])[0].expect("frame")[3];
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{}],["c",5,"RCTRawText",{"text":""}],
                ["k",3,[5]],["k",1,[3]],["r",1]]"#,
        );
        assert_eq!(height(&host), 0.0);
        commit(&mut host, r#"[["u",5,{"text":"Required"}]]"#);
        assert_eq!(height(&host), 16.0);
        // Its padding stays, as in CSS.
        commit(&mut host, r#"[["u",3,{"padding":3}],["u",5,{"text":""}]]"#);
        assert_eq!(height(&host), 6.0);
    }

    #[test]
    fn a_side_taken_off_falls_back_to_the_shorthand() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{"alignItems":"flex-start"}],
                ["c",3,"RCTView",{"paddingHorizontal":8,"paddingVertical":16}],
                ["k",1,[3]],["r",1]]"#,
        );
        // `px-2 py-4` becomes `p-4`.
        commit(
            &mut host,
            r#"[["u",3,{"padding":16,"paddingHorizontal":null,"paddingVertical":null}]]"#,
        );
        let size = host
            .tree
            .layout(host.nodes[&3].taffy.unwrap())
            .unwrap()
            .size;
        assert_eq!((size.width, size.height), (32.0, 32.0));
    }

    #[test]
    fn a_look_carries_the_border_of_each_side() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        // Top, right, bottom, left of the only look op sent for view 3.
        let widths = |buf: &[u8]| -> Vec<f32> {
            let at = buf
                .windows(5)
                .position(|w| w[0] == OP_VIEW_STYLE && w[1..5] == 3i32.to_le_bytes())
                .expect("look op")
                + 13;
            buf[at..at + 16]
                .chunks(4)
                .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                .collect()
        };
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"height":10,"borderTopWidth":1}],
                ["k",1,[3]],["r",1]]"#,
        );
        assert_eq!(widths(&first), vec![1.0, 0.0, 0.0, 0.0]);
        // A side wins over the shorthand, as in the layout.
        let (second, _) = commit(
            &mut host,
            r#"[["u",3,{"borderWidth":2,"borderTopWidth":0,"borderLeftWidth":4}]]"#,
        );
        assert_eq!(widths(&second), vec![0.0, 2.0, 2.0, 4.0]);
        let (third, _) = commit(
            &mut host,
            r#"[["u",3,{"borderTopWidth":null,"borderLeftWidth":null}]]"#,
        );
        assert_eq!(widths(&third), vec![2.0; 4]);
    }

    #[test]
    fn a_gradient_goes_just_before_its_look_and_is_cleared_once() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],
                ["c",3,"RCTView",{"height":10,"backgroundGradient":"90 0 0 4294901760 0 4278190335 1"}],
                ["k",1,[3]],["r",1]]"#,
        );
        let at = first
            .windows(5)
            .position(|w| w[0] == OP_GRADIENT && w[1..5] == 3i32.to_le_bytes())
            .expect("gradient op");
        // angle, corner, two stops
        assert_eq!(
            f32::from_le_bytes(first[at + 5..at + 9].try_into().unwrap()),
            90.0
        );
        assert_eq!(&first[at + 9..at + 11], &[0, 0]);
        assert_eq!(
            i32::from_le_bytes(first[at + 11..at + 15].try_into().unwrap()),
            2
        );
        assert_eq!(
            i32::from_le_bytes(first[at + 15..at + 19].try_into().unwrap()),
            0xffff0000u32 as i32
        );
        assert_eq!(first[at + 31], OP_VIEW_STYLE);
        // The root, which has none, never gets one.
        assert_eq!(
            codes(&first).iter().filter(|c| **c == OP_GRADIENT).count(),
            1
        );
        // The look changes: the gradient goes again with it, for the view redraws both.
        let (second, _) = commit(&mut host, r#"[["u",3,{"opacity":0.5}]]"#);
        assert_eq!(codes(&second), vec![OP_GRADIENT, OP_VIEW_STYLE]);
        // A corner.
        let (third, _) = commit(
            &mut host,
            r#"[["u",3,{"backgroundGradient":"180 -1 1 4294901760 0 4278190335 1"}]]"#,
        );
        assert_eq!(&third[9..11], &[0xff, 1]);
        // Gone: sent once with no stops, then never again.
        let (fourth, _) = commit(&mut host, r#"[["u",3,{"backgroundGradient":null}]]"#);
        assert_eq!(codes(&fourth), vec![OP_GRADIENT, OP_VIEW_STYLE]);
        assert_eq!(&fourth[11..15], &0i32.to_le_bytes());
        let (fifth, _) = commit(&mut host, r#"[["u",3,{"opacity":1}]]"#);
        assert_eq!(codes(&fifth), vec![OP_VIEW_STYLE]);
    }

    #[test]
    fn a_gradient_that_is_not_orbit_s_is_no_gradient() {
        for bad in [
            "",
            "90 0 0 4294901760 0",
            "90 2 0 4294901760 0 4278190335 1",
            "90 0 0 4294901760 0 4278190335",
            "90 0 0 -1 0 4278190335 1",
            "90 0 0 4294967296 0 4278190335 1",
            "NaN 0 0 4294901760 0 4278190335 1",
            "90 0 0 red 0 blue 1",
        ] {
            assert_eq!(gradient(&Value::String(bad.into())), None, "{bad:?}");
        }
        let many = format!("0 0 0{}", " 4294901760 0".repeat(MAX_GRADIENT_STOPS + 1));
        assert_eq!(gradient(&Value::String(many)), None);
        assert_eq!(gradient(&serde_json::json!(5)), None);
    }

    #[test]
    fn a_vector_is_a_leaf_sent_with_its_paths_once_per_change() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let icon = r##"{"color":-16777216,"root":{"t":"svg","a":{"viewBox":"0 0 24 24","fill":"none","stroke":"currentColor"},"c":[{"t":"path","a":{"d":"M5 12h14"}}]}}"##;
        let (first, _) = commit(
            &mut host,
            &format!(
                r#"[["c",1,"RCTView",{{}}],["c",3,"OrbitVector",{{"width":24,"height":24,"vector":{icon}}}],["k",1,[3]],["r",1]]"#
            ),
        );
        let size = host
            .tree
            .layout(host.nodes[&3].taffy.unwrap())
            .unwrap()
            .size;
        assert_eq!((size.width, size.height), (24.0, 24.0));
        assert_eq!(codes(&first).iter().filter(|c| **c == OP_VECTOR).count(), 1);
        let create = first
            .windows(6)
            .position(|w| w[0] == OP_CREATE && w[1..5] == 3i32.to_le_bytes())
            .unwrap();
        assert_eq!(first[create + 5], KIND_VECTOR);

        // A resize alone sends no paths; a new drawing does.
        let (second, _) = commit(&mut host, r#"[["u",3,{"width":32,"height":32}]]"#);
        assert!(!codes(&second).contains(&OP_VECTOR));
        let red = icon.replace("-16777216", "-65536");
        let (third, _) = commit(&mut host, &format!(r#"[["u",3,{{"vector":{red}}}]]"#));
        assert_eq!(codes(&third), vec![OP_VECTOR]);

        let broken = r#"[["u",3,{"vector":{"root":{"t":"svg","a":{"viewBox":"0 0 1 1"},"c":[{"t":"path","a":{"d":"M0 0 Q"}}]}}}]]"#;
        // Path data in error is drawn up to the error and reported, not refused.
        let (_, info) = commit(&mut host, broken);
        assert_eq!(info.warnings.len(), 1);
    }

    #[test]
    fn an_image_is_a_leaf_sized_by_its_style_and_sent_with_its_source() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (first, info) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],
                ["c",3,"OrbitImage",{"width":"100%","aspectRatio":1.5,"borderRadius":8,"src":"https://cdn.example.com/a.jpg","alt":"Plage","objectFit":"cover"}],
                ["c",5,"OrbitImage",{"src":"asset:logo.png"}],
                ["k",1,[3,5]],["r",1]]"#,
        );
        assert_eq!(info.measures, 0, "an image is never measured");
        let size = |tag: i32| {
            host.tree
                .layout(host.nodes[&tag].taffy.unwrap())
                .unwrap()
                .size
        };
        assert_eq!((size(3).width, size(3).height), (300.0, 200.0));
        // Unsized, it gets no height (stretched across the column, as any
        // item): its box does not wait for the decode to learn a size.
        assert_eq!((size(5).width, size(5).height), (300.0, 0.0));
        assert_eq!(codes(&first).iter().filter(|c| **c == OP_IMAGE).count(), 2);
        let json = String::from_utf8_lossy(&first);
        assert!(
            json.contains(r#"{"alt":"Plage","fit":"cover","rendering":"auto","src":"https://cdn.example.com/a.jpg"}"#),
            "{json}"
        );
        assert!(
            json.contains(r#""fit":"fill""#),
            "CSS's default fit: {json}"
        );

        // Pixel art: `pixelated` and `crisp-edges` turn smoothing off, and
        // changing only that sends the image op again.
        let (pixel, _) = commit(&mut host, r#"[["u",5,{"imageRendering":"pixelated"}]]"#);
        assert_eq!(codes(&pixel), vec![OP_IMAGE]);
        assert!(
            String::from_utf8_lossy(&pixel).contains(r#""rendering":"pixelated""#),
            "{}",
            String::from_utf8_lossy(&pixel)
        );
        let (crisp, _) = commit(&mut host, r#"[["u",5,{"imageRendering":"crisp-edges"}]]"#);
        assert!(codes(&crisp).is_empty(), "crisp-edges draws as pixelated");
        let (smooth, _) = commit(&mut host, r#"[["u",5,{"imageRendering":"auto"}]]"#);
        assert_eq!(codes(&smooth), vec![OP_IMAGE]);

        // A sprite cut from an atlas: the view box travels with the image,
        // and only when there is one.
        let (cut, _) = commit(
            &mut host,
            r#"[["u",5,{"objectViewBox":"xywh 16 0 16 16"}]]"#,
        );
        assert_eq!(codes(&cut), vec![OP_IMAGE]);
        assert!(
            String::from_utf8_lossy(&cut).contains(r#""viewBox":"xywh 16 0 16 16""#),
            "{}",
            String::from_utf8_lossy(&cut)
        );
        let (whole, _) = commit(&mut host, r#"[["u",5,{"objectViewBox":null}]]"#);
        assert_eq!(codes(&whole), vec![OP_IMAGE]);
        assert!(!String::from_utf8_lossy(&whole).contains("viewBox"));

        // A new source: one IMAGE op; a resize alone: only the frame.
        let (second, _) = commit(&mut host, r#"[["u",5,{"src":"bytes:2"}]]"#);
        assert_eq!(codes(&second), vec![OP_IMAGE]);
        let (third, _) = commit(&mut host, r#"[["u",5,{"width":40,"height":40}]]"#);
        assert_eq!(codes(&third), vec![OP_FRAME]);
    }

    #[test]
    fn frames_are_in_the_roots_coordinates_and_hidden_nodes_take_no_room() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{"padding":10}],
                ["c",3,"RCTView",{"height":0,"display":"none"}],
                ["c",5,"RCTView",{"paddingTop":4}],
                ["c",7,"RCTView",{"height":30}],
                ["c",9,"RCTView",{"height":40}],
                ["k",5,[7,9]],["k",1,[3,5]],["r",1]]"#,
        );
        let frames = host.frames(&[3, 7, 9, 42]);
        assert_eq!(frames[0].map(|f| f[3]), Some(0.0));
        // 10 of the root's padding, 4 of the container's: the hidden spacer takes none.
        assert_eq!(frames[1], Some([10.0, 14.0, 280.0, 30.0]));
        assert_eq!(frames[2], Some([10.0, 44.0, 280.0, 40.0]));
        assert_eq!(frames[3], None);
    }

    /// The frames of the children of a grid, each 10 high unless it says.
    fn grid(grid: &str, items: &[&str]) -> Vec<[f32; 4]> {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let mut ops = vec![format!(
            r#"["c",1,"RCTView",{{}}],["c",3,"RCTView",{{"display":"grid",{grid}}}]"#
        )];
        let tags: Vec<i32> = (0..items.len() as i32).map(|i| 5 + 2 * i).collect();
        for (tag, item) in tags.iter().zip(items) {
            let inner = tag + 100;
            ops.push(format!(
                r#"["c",{tag},"RCTView",{{{item}}}],["c",{inner},"RCTView",{{"width":20,"height":10}}],["k",{tag},[{inner}]]"#
            ));
        }
        ops.push(format!(r#"["k",3,{tags:?}],["k",1,[3]],["r",1]"#));
        commit(&mut host, &format!("[{}]", ops.join(",")));
        host.frames(&tags).into_iter().flatten().collect()
    }

    #[test]
    fn a_grid_places_its_items_in_tracks() {
        let thirds = r#""gridTemplateColumns":"[{\"repeat\":3,\"tracks\":[{\"min\":0,\"max\":\"1fr\"}]}]","columnGap":15,"rowGap":5"#;
        assert_eq!(
            grid(thirds, &["", "", r#""gridColumnStart":"span 2""#, ""]),
            [
                [0.0, 0.0, 90.0, 10.0],
                [105.0, 0.0, 90.0, 10.0],
                [0.0, 15.0, 195.0, 10.0],
                [210.0, 15.0, 90.0, 10.0]
            ]
        );
        assert_eq!(
            grid(
                thirds,
                &[
                    r#""gridColumnStart":1,"gridColumnEnd":-1"#,
                    r#""gridColumnStart":3"#
                ]
            ),
            [[0.0, 0.0, 300.0, 10.0], [210.0, 15.0, 90.0, 10.0]]
        );
        assert_eq!(
            grid(
                r#""gridTemplateColumns":"[50,\"1fr\",\"auto\"]","width":200"#,
                &["", "", ""]
            ),
            [
                [0.0, 0.0, 50.0, 10.0],
                [50.0, 0.0, 130.0, 10.0],
                [180.0, 0.0, 20.0, 10.0]
            ]
        );
        // As many as there is room for.
        let filled = grid(
            r#""gridTemplateColumns":"[{\"repeat\":\"auto-fill\",\"tracks\":[{\"min\":80,\"max\":\"1fr\"}]}]""#,
            &[""; 4],
        );
        assert_eq!(filled[3], [0.0, 10.0, 100.0, 10.0]);
        let down = r#""gridAutoFlow":"column","gridAutoColumns":"[\"1fr\"]""#;
        assert_eq!(grid(down, &["", ""])[1], [150.0, 0.0, 150.0, 10.0]);
    }

    #[test]
    fn inline_boxes_share_a_line_while_they_are_alone() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let boxed = |tag: i32| {
            format!(
                r#"["c",{tag},"RCTView",{{"inline":"right","padding":5}}],["c",{0},"RCTView",{{"width":30,"height":10}}],["k",{tag},[{0}]]"#,
                tag + 1
            )
        };
        let ops = format!(
            r#"[["c",1,"RCTView",{{}}],["c",2,"RCTView",{{}}],{},{},["k",2,[3,5]],["k",1,[2]],["r",1]]"#,
            boxed(3),
            boxed(5)
        );
        commit(&mut host, &ops);
        let at = |host: &Host| host.frames(&[3, 5, 7]).map_whole();
        assert_eq!(
            at(&host)[..2],
            [[220.0, 0.0, 40.0, 20.0], [260.0, 0.0, 40.0, 20.0]]
        );
        assert!(commit(&mut host, "[]").0.is_empty());
        // Beside a block: each on its own.
        commit(
            &mut host,
            r#"[["c",7,"RCTView",{"height":10}],["k",2,[3,7,5]]]"#,
        );
        assert_eq!(
            at(&host),
            [
                [260.0, 0.0, 40.0, 20.0],
                [260.0, 30.0, 40.0, 20.0],
                [0.0, 20.0, 300.0, 10.0],
            ]
        );
        // None left: blocks again.
        commit(&mut host, r#"[["k",2,[7]]]"#);
        assert_eq!(at(&host)[2], [0.0, 0.0, 300.0, 10.0]);
    }

    /// A cell with a text of `letters` letters (7 dp each, and what encodes it).
    fn cell(tag: i32, letters: usize, props: &str) -> String {
        let (text, raw) = (tag + 1, tag + 2);
        format!(
            r#"["c",{tag},"RCTView",{{"table":"cell"{props}}}],["c",{text},"RCTView",{{"width":{letters},"height":10}}],
               ["c",{raw},"RCTView",{{}}],["k",{tag},[{text},{raw}]]"#
        )
    }

    #[test]
    fn a_table_s_rows_share_their_columns() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let row = |tag: i32, cells: [i32; 2]| {
            format!(
                r#"["c",{tag},"RCTView",{{"table":"row"}}],["k",{tag},[{},{}]]"#,
                cells[0], cells[1]
            )
        };
        let ops = [
            r#"["c",1,"RCTView",{}],["c",2,"RCTView",{"table":"table"}],["c",3,"RCTView",{}]"#
                .to_owned(),
            cell(10, 20, ""),
            cell(20, 50, ""),
            cell(30, 100, ""),
            cell(40, 10, r#","height":40"#),
            row(4, [10, 20]),
            row(5, [30, 40]),
            r#"["k",3,[4,5]],["k",2,[3]],["k",1,[2]],["r",1]"#.to_owned(),
        ];
        commit(&mut host, &format!("[{}]", ops.join(",")));
        let at = |host: &Host| host.frames(&[10, 20, 30, 40]).map_whole();
        // 100 and 50 wide at most: two thirds of the room, and one.
        assert_eq!(
            at(&host),
            [
                [0.0, 0.0, 200.0, 10.0],
                [200.0, 0.0, 100.0, 10.0],
                [0.0, 10.0, 200.0, 40.0],
                [200.0, 10.0, 100.0, 40.0],
            ]
        );
        // Nothing changed: no cell is measured, no row told again.
        let (out, _) = commit(&mut host, "[]");
        assert!(out.is_empty());

        // A column that says its width leaves the rest to the other.
        commit(&mut host, r#"[["u",20,{"width":60}]]"#);
        assert_eq!(at(&host)[3], [240.0, 10.0, 60.0, 40.0]);
        // A cell that grows, in a table with no room left: at its content.
        commit(&mut host, r#"[["u",31,{"width":280}]]"#);
        assert_eq!(at(&host)[1], [280.0, 0.0, 60.0, 10.0]);
        // One over both columns.
        commit(
            &mut host,
            r#"[["u",20,{"width":null}],["u",31,{"width":100}],["u",30,{"colspan":2}],["k",5,[30]]]"#,
        );
        assert_eq!(host.frames(&[30]).map_whole()[0][2], 300.0);
    }

    trait Whole {
        fn map_whole(self) -> Vec<[f32; 4]>;
    }
    impl Whole for Vec<Option<[f32; 4]>> {
        fn map_whole(self) -> Vec<[f32; 4]> {
            self.into_iter().map(Option::unwrap_or_default).collect()
        }
    }

    #[test]
    fn a_grid_aligns_what_does_not_fill_its_cell() {
        let halves = r#""gridTemplateColumns":"[\"1fr\",\"1fr\"]","gridTemplateRows":"[40]""#;
        let centred = format!(r#"{halves},"justifyItems":"center","alignItems":"center""#);
        assert_eq!(grid(&centred, &[""]), [[65.0, 15.0, 20.0, 10.0]]);
        let fitted = [
            r#""width":"fit-content""#,
            r#""justifySelf":"flex-end","height":"fit-content""#,
        ];
        assert_eq!(
            grid(halves, &fitted),
            [[0.0, 0.0, 20.0, 40.0], [280.0, 0.0, 20.0, 10.0]]
        );
        // What clips closes with its row.
        let closed = r#""gridTemplateRows":"[\"0fr\"]""#;
        assert_eq!(grid(closed, &[r#""overflow":"hidden""#])[0][3], 0.0);
        assert_eq!(grid(closed, &[""])[0][3], 10.0);
    }

    #[test]
    fn a_grid_told_nonsense_still_lays_out() {
        for tracks in [
            "auto-fill(auto)",
            "auto-fill(10) auto-fill(10)",
            "auto-fill(10) auto",
            "auto-fill()",
            "auto-fill(0)",
            "minmax(1fr,2)",
            "minmax(",
            "NaNfr",
            "-5",
            "inf%",
        ] {
            let said = format!(r#""gridTemplateColumns":"{tracks}""#);
            assert_eq!(
                grid(&said, &["", r#""gridRowStart":"span 0""#]).len(),
                2,
                "{tracks}"
            );
        }
    }

    #[test]
    fn a_translate_moves_a_view_and_what_it_holds_but_nothing_beside_it() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],
                ["c",3,"RCTView",{"width":40,"height":20,"shiftX":-2,"shiftXPercent":100,"shiftYPercent":-50}],
                ["c",5,"RCTView",{"height":10}],["c",7,"RCTView",{"height":30}],
                ["k",3,[5]],["k",1,[3,7]],["r",1]]"#,
        );
        let frames = host.frames(&[3, 5, 7]);
        assert_eq!(frames[0], Some([38.0, -10.0, 40.0, 20.0]));
        assert_eq!(frames[1], Some([38.0, -10.0, 40.0, 10.0]));
        assert_eq!(frames[2], Some([0.0, 20.0, 300.0, 30.0]));
        commit(
            &mut host,
            r#"[["u",3,{"shiftX":null,"shiftXPercent":null}]]"#,
        );
        assert_eq!(host.frames(&[3])[0], Some([0.0, -10.0, 40.0, 20.0]));
    }

    #[test]
    fn a_box_that_fits_its_content_is_not_stretched() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"width":"fit-content"}],
                ["c",5,"RCTView",{"width":50,"height":10}],
                ["c",7,"RCTView",{"alignItems":"center"}],["c",9,"RCTView",{"width":"fit-content"}],
                ["c",11,"RCTView",{"width":50,"height":10}],
                ["c",13,"RCTView",{"flexDirection":"row","height":40}],["c",15,"RCTView",{"height":"fit-content"}],
                ["c",17,"RCTView",{"width":50,"height":10}],
                ["k",3,[5]],["k",9,[11]],["k",7,[9]],["k",15,[17]],["k",13,[15]],["k",1,[3,7,13]],["r",1]]"#,
        );
        let frames = host.frames(&[3, 9, 15]);
        assert_eq!(frames[0], Some([0.0, 0.0, 50.0, 10.0]));
        assert_eq!(frames[1], Some([125.0, 10.0, 50.0, 10.0]));
        assert_eq!(frames[2], Some([0.0, 20.0, 50.0, 10.0]));
        commit(&mut host, r#"[["u",3,{"width":null}]]"#);
        assert_eq!(host.frames(&[3])[0], Some([0.0, 0.0, 300.0, 10.0]));
    }

    #[test]
    fn semantics_are_sent_when_js_sends_them_and_when_they_change() {
        let mut host = Host::default();
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"semantics":{"role":"button","press":true}}],
                ["k",1,[3]],["r",1]]"#,
        );
        let sent = |ops: &[u8]| codes(ops).iter().filter(|c| **c == OP_SEMANTICS).count();
        assert_eq!(sent(&first), 1);
        let said = br#"{"press":true,"role":"button"}"#;
        assert!(first.windows(said.len()).any(|w| w == said));
        let (same, _) = commit(&mut host, r#"[["u",3,{"height":50}]]"#);
        assert_eq!(sent(&same), 0);
        let (none, _) = commit(&mut host, r#"[["u",3,{"semantics":null}]]"#);
        assert_eq!(codes(&none), vec![OP_SEMANTICS]);
    }

    #[test]
    fn a_text_s_elements_are_told_by_their_bytes() {
        let mut host = Host::default();
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{}],["c",5,"RCTRawText",{"text":"né "}],
                ["c",7,"RCTVirtualText",{"textDecoration":"underline","gestures":1,"semantics":{"role":"link"}}],
                ["c",9,"RCTRawText",{"text":"here"}],["c",11,"RCTVirtualText",{}],["c",13,"RCTRawText",{"text":"!"}],
                ["k",7,[9]],["k",11,[13]],["k",3,[5,7,11]],["k",1,[3]],["r",1]]"#,
        );
        let runs = |ops: &[u8]| codes(ops).iter().filter(|c| **c == OP_RUNS).count();
        let holds = |ops: &[u8], said: &str| ops.windows(said.len()).any(|w| w == said.as_bytes());
        assert_eq!(runs(&first), 1);
        assert!(holds(&first, r#"[[7,4,8,{"role":"link"}]]"#));
        let flags = ((400i32 << 4) | 4).to_le_bytes();
        assert!(first.windows(4).any(|w| w == flags));
        let (longer, _) = commit(&mut host, r#"[["u",9,{"text":"there"}]]"#);
        assert!(holds(&longer, r#"[[7,4,9,{"role":"link"}]]"#));
        let (gone, _) = commit(&mut host, r#"[["k",3,[5,11]]]"#);
        assert!(holds(&gone, "[]"));
        assert_eq!(runs(&gone), 1);
        // A host that never asked what elements are hears of none.
        let (plain, _) = commit(&mut Host::default(), &nested_spans(3));
        assert_eq!(runs(&plain), 0);
    }

    #[test]
    fn effects_are_sent_when_a_view_has_any_and_when_they_change() {
        let mut host = Host::default();
        let (first, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],
                ["c",3,"RCTView",{"height":40,"shadowY":10,"shadowBlur":15,"shadowSpread":-3,"shadowColor":436207616}],
                ["c",5,"RCTView",{"height":40,"backdropBlur":16,"overflow":"hidden"}],
                ["k",1,[3,5]],["r",1]]"#,
        );
        // Two views have effects; the root has none and gets no op.
        assert_eq!(
            codes(&first).iter().filter(|c| **c == OP_EFFECTS).count(),
            2
        );
        let at = first
            .windows(5)
            .position(|w| w[0] == OP_EFFECTS && w[1..5] == 3i32.to_le_bytes())
            .expect("the shadowed view's effects");
        let f = |i: usize| {
            f32::from_le_bytes(first[at + 5 + 4 * i..at + 9 + 4 * i].try_into().unwrap())
        };
        assert_eq!((f(0), f(1), f(2), f(3)), (0.0, 10.0, 15.0, -3.0));
        // Unchanged: nothing; the shadow removed: one op, back to none.
        let (second, _) = commit(&mut host, r#"[["u",5,{"height":50}]]"#);
        assert!(!codes(&second).contains(&OP_EFFECTS));
        let (third, _) = commit(
            &mut host,
            r#"[["u",3,{"shadowY":null,"shadowBlur":null,"shadowSpread":null,"shadowColor":null}]]"#,
        );
        assert_eq!(codes(&third), vec![OP_EFFECTS]);
    }

    #[test]
    fn a_commit_keeps_the_gesture_tree_the_ui_thread_recognizes_on() {
        // Tags of their own: the gesture tree is shared by every host in the process.
        let mut host = Host::default();
        commit(
            &mut host,
            r#"[["c",901,"RCTScrollView",{}],["c",903,"RCTView",{}],
                ["c",905,"RCTView",{"height":40,"gestures":1}],["c",907,"RCTText",{}],
                ["k",905,[907]],["k",903,[905]],["k",901,[903]],["r",901]]"#,
        );
        let tap = |host_tag: i32| {
            let mut out = Vec::new();
            gesture::with(|g| {
                g.touch(gesture::DOWN, 5.0, 5.0, 0, host_tag, &mut out);
                g.touch(gesture::UP, 5.0, 5.0, 300_000_000, host_tag, &mut out);
            });
            out
        };
        // A tap on the row's text presses the row (in a scroll view: the
        // feedback flashes on release, then the event).
        let out = tap(907);
        assert_eq!(out.first(), Some(&gesture::CMD_PRESSED));
        assert_eq!(out[1..5], 905i32.to_le_bytes());
        assert!(out.windows(8).any(|w| w == b"topPress"));
        // Its haptic feedback comes with the press, and goes with the prop.
        let buzz = [&[gesture::CMD_HAPTIC][..], &905i32.to_le_bytes(), &[2]].concat();
        let buzzes = |out: &[u8]| out.windows(6).any(|w| w == buzz);
        assert!(!buzzes(&out));
        commit(&mut host, r#"[["u",905,{"haptic":2}]]"#);
        assert!(buzzes(&tap(907)));
        commit(&mut host, r#"[["u",905,{"haptic":0}]]"#);
        assert!(!buzzes(&tap(907)));
        // Its handler gone: nothing.
        commit(&mut host, r#"[["u",905,{"gestures":0}]]"#);
        assert!(tap(907).is_empty());
    }

    #[test]
    fn drops_nodes_that_left_the_tree() {
        let mut host = Host::default();
        commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{}],["k",1,[3]],["r",1]]"#,
        );
        let (out, info) = commit(&mut host, r#"[["k",1,[]]]"#);
        assert_eq!(info.deleted, vec![3]);
        assert_eq!(codes(&out), vec![OP_CHILDREN, OP_DELETE]);
    }

    #[test]
    fn mounting_again_sends_the_whole_tree_and_measures_its_texts_again() {
        let mut host = Host::default();
        let tree = r#"[["c",1,"RCTView",{}],["c",2,"RCTText",{}],["c",3,"RCTRawText",{"text":"hi"}],["k",2,[3]],["k",1,[2]],["r",1]]"#;
        let (first, _) = commit(&mut host, tree);
        let (idle, info) = commit(&mut host, "[]");
        assert!(idle.is_empty());
        assert_eq!(info.measures, 0);
        let (again, info) = commit(&mut host, r#"[["m",1]]"#);
        assert_eq!(again, first);
        assert!(info.deleted.is_empty());
        assert!(info.measures > 0);
    }

    /// Frames of every tag in `tags`, in the root's coordinates.
    fn layout_of(ops: &str, tags: &[i32]) -> Vec<Option<[f32; 4]>> {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        commit(&mut host, ops);
        host.frames(tags)
    }

    /// The boxes React Native's rules give, checked against the frames taffy
    /// 0.9 produced before the move to 0.15 (identical on every scene): an
    /// absolute child placed in its parent, insets moving an in-flow box,
    /// alignment, min/max sizes (unparseable means no bound), wrapping, flex
    /// sizing, aspect ratio, a measured text in a padded box, a scroll view.
    #[test]
    fn lays_out_boxes_by_react_natives_rules() {
        type Frames = Vec<Option<[f32; 4]>>;
        let scenes: &[(&str, &[i32], Frames)] = &[
            // absolute child of a nested box: placed in its parent, insets from it
            (
                r#"[["c",1,"RCTView",{"padding":10}],["c",3,"RCTView",{"margin":20,"height":100,"padding":5}],
                ["c",5,"RCTView",{"position":"absolute","top":4,"right":6,"width":30,"height":30}],
                ["c",7,"RCTView",{"position":"absolute","left":"10%","bottom":0,"height":10,"right":0}],
                ["k",3,[5,7]],["k",1,[3]],["r",1]]"#,
                &[3, 5, 7],
                vec![
                    Some([30.0, 30.0, 240.0, 100.0]),
                    Some([234.0, 34.0, 30.0, 30.0]),
                    Some([54.0, 120.0, 216.0, 10.0]),
                ],
            ),
            // a sprite cut from an atlas: the whole atlas, absolute and wider
            // than its box, keeps its own width
            (
                r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"position":"absolute","width":64,"height":64,"overflow":"hidden"}],
                ["c",5,"OrbitImage",{"position":"absolute","left":-64,"top":0,"width":512,"height":256,"src":"asset:atlas.png"}],
                ["k",3,[5]],["k",1,[3]],["r",1]]"#,
                &[3, 5],
                vec![
                    Some([0.0, 0.0, 64.0, 64.0]),
                    Some([-64.0, 0.0, 512.0, 256.0]),
                ],
            ),
            // insets on an in-flow box move it (relative positioning)
            (
                r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"height":40,"top":7,"left":9}],["c",5,"RCTView",{"height":40}],
                ["k",1,[3,5]],["r",1]]"#,
                &[3, 5],
                vec![
                    Some([9.0, 7.0, 300.0, 40.0]),
                    Some([0.0, 40.0, 300.0, 40.0]),
                ],
            ),
            // alignment: center, flex-end, space-between, alignSelf, stretch by default
            (
                r#"[["c",1,"RCTView",{"flexDirection":"row","justifyContent":"space-between","alignItems":"center","height":100}],
                ["c",3,"RCTView",{"width":50,"height":20}],["c",5,"RCTView",{"width":50,"alignSelf":"stretch"}],
                ["c",7,"RCTView",{"width":50,"height":30,"alignSelf":"flex-end"}],
                ["c",9,"RCTView",{"height":60}],["c",11,"RCTView",{"height":10,"marginHorizontal":15}],
                ["k",9,[11]],["k",1,[3,5,7]],["c",13,"RCTView",{}],["k",13,[1,9]],["r",13]]"#,
                &[1, 3, 5, 7, 9, 11],
                vec![
                    Some([0.0, 0.0, 300.0, 100.0]),
                    Some([0.0, 40.0, 50.0, 20.0]),
                    Some([125.0, 0.0, 50.0, 100.0]),
                    Some([250.0, 70.0, 50.0, 30.0]),
                    Some([0.0, 100.0, 300.0, 60.0]),
                    Some([15.0, 100.0, 270.0, 10.0]),
                ],
            ),
            // justify center / flex-end, space-around, space-evenly
            (
                r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"flexDirection":"row","justifyContent":"center","height":20}],
                ["c",5,"RCTView",{"width":40,"height":10}],["c",7,"RCTView",{"flexDirection":"row","justifyContent":"space-evenly","height":20}],
                ["c",9,"RCTView",{"width":40,"height":10}],["c",11,"RCTView",{"width":40,"height":10}],
                ["k",3,[5]],["k",7,[9,11]],["k",1,[3,7]],["r",1]]"#,
                &[5, 9, 11],
                vec![
                    Some([130.0, 0.0, 40.0, 10.0]),
                    Some([73.0, 20.0, 40.0, 10.0]),
                    Some([187.0, 20.0, 40.0, 10.0]),
                ],
            ),
            // min / max sizes: lengths, percentages, unparseable values
            (
                r#"[["c",1,"RCTView",{"alignItems":"flex-start"}],["c",3,"RCTView",{"minWidth":120,"height":10}],
                ["c",5,"RCTView",{"width":250,"maxWidth":"50%","height":10}],["c",7,"RCTView",{"maxWidth":"wide","width":200,"height":10}],
                ["c",9,"RCTView",{"minHeight":"nope","height":10,"width":10}],["c",11,"RCTView",{"flex":1,"maxHeight":50}],
                ["k",1,[3,5,7,9,11]],["r",1]]"#,
                &[3, 5, 7, 9, 11],
                vec![
                    Some([0.0, 0.0, 120.0, 10.0]),
                    Some([0.0, 10.0, 150.0, 10.0]),
                    Some([0.0, 20.0, 200.0, 10.0]),
                    Some([0.0, 30.0, 10.0, 10.0]),
                    Some([0.0, 40.0, 0.0, 50.0]),
                ],
            ),
            // wrap, flex grow / shrink / basis, aspect ratio, percentage widths
            (
                r#"[["c",1,"RCTView",{"flexDirection":"row","flexWrap":"wrap","padding":4}],
                ["c",3,"RCTView",{"width":"40%","aspectRatio":2}],["c",5,"RCTView",{"width":"40%","height":15}],
                ["c",7,"RCTView",{"width":"40%","height":25}],["c",9,"RCTView",{"flexGrow":1,"height":5}],
                ["c",11,"RCTView",{"flexDirection":"row","height":30}],["c",13,"RCTView",{"flex":1}],["c",15,"RCTView",{"flex":2}],
                ["c",17,"RCTView",{"flexBasis":60,"flexShrink":1}],["k",11,[13,15,17]],
                ["c",19,"RCTView",{}],["k",1,[3,5,7,9]],["k",19,[1,11]],["r",19]]"#,
                &[1, 3, 5, 7, 9, 13, 15, 17],
                vec![
                    Some([0.0, 0.0, 300.0, 91.0]),
                    Some([4.0, 4.0, 117.0, 58.0]),
                    Some([121.0, 4.0, 117.0, 15.0]),
                    Some([4.0, 62.0, 117.0, 25.0]),
                    Some([121.0, 62.0, 175.0, 5.0]),
                    Some([0.0, 91.0, 80.0, 30.0]),
                    Some([80.0, 91.0, 160.0, 30.0]),
                    Some([240.0, 91.0, 60.0, 30.0]),
                ],
            ),
            // measured text in a padded, bordered box, wrapping under a narrow width
            (
                r#"[["c",1,"RCTView",{"alignItems":"flex-start"}],["c",3,"RCTText",{"fontSize":12,"padding":6,"borderWidth":2}],
                ["c",5,"RCTRawText",{"text":"hello world"}],["c",7,"RCTText",{"fontSize":12,"width":40,"paddingHorizontal":3}],
                ["c",9,"RCTRawText",{"text":"a long sentence that wraps"}],["k",3,[5]],["k",7,[9]],["k",1,[3,7]],["r",1]]"#,
                &[3, 7],
                // Without a measurer the host takes 7 px per byte of the
                // encoded runs: 268 before each run carried its family and
                // its letter spacing (8 bytes more, 56 px), past the 300 px
                // the text has.
                vec![Some([0.0, 0.0, 300.0, 32.0]), Some([0.0, 32.0, 40.0, 16.0])],
            ),
            // scroll view: content child grows past the frame
            (
                r#"[["c",1,"RCTView",{}],["c",3,"RCTScrollView",{"height":100}],["c",5,"RCTView",{}],
                ["c",7,"RCTView",{"height":400}],["k",5,[7]],["k",3,[5]],["k",1,[3]],["r",1]]"#,
                &[3, 5, 7],
                vec![
                    Some([0.0, 0.0, 300.0, 100.0]),
                    Some([0.0, 0.0, 300.0, 400.0]),
                    Some([0.0, 0.0, 300.0, 400.0]),
                ],
            ),
        ];
        for (i, (ops, tags, expected)) in scenes.iter().enumerate() {
            assert_eq!(&layout_of(ops, tags), expected, "scene {i}");
        }
    }

    /// A text's family, inherited and overridden, goes with each run after
    /// its flags; the default is an empty name. An input takes it in its JSON.
    #[test]
    fn carries_the_font_family_in_each_run() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (batch, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{"fontSize":12,"fontFamily":"Atkinson"}],
            ["c",5,"RCTRawText",{"text":"a"}],["c",7,"RCTText",{"fontFamily":"monospace"}],
            ["c",9,"RCTRawText",{"text":"b"}],["c",11,"RCTText",{}],["c",13,"RCTRawText",{"text":"c"}],
            ["c",15,"OrbitTextInput",{"fontFamily":"Atkinson","text":""}],
            ["k",7,[9]],["k",3,[5,7]],["k",11,[13]],["k",1,[3,11,15]],["r",1]]"#,
        );
        let families = |payload: &[u8]| {
            // The box's insets, 4 f32, then:
            // align u8, lineHeight f32, runs i32; a run: color, size, flags,
            // family (len + bytes), letter spacing, text (len + bytes).
            let int =
                |at: usize| i32::from_le_bytes(payload[at..at + 4].try_into().unwrap()) as usize;
            let mut at = 16 + 5;
            let runs = int(at);
            at += 4;
            let mut out = Vec::new();
            for _ in 0..runs {
                at += 12;
                let len = int(at);
                out.push(String::from_utf8(payload[at + 4..at + 4 + len].to_vec()).unwrap());
                at += 4 + len;
                at += 4;
                at += 4 + int(at);
            }
            out
        };
        let texts: Vec<Vec<String>> = text_payloads(&batch).iter().map(|p| families(p)).collect();
        assert!(
            texts.contains(&vec!["Atkinson".to_string(), "monospace".to_string()]),
            "{texts:?}"
        );
        assert!(texts.contains(&vec![String::new()]), "{texts:?}");
        assert!(String::from_utf8_lossy(&batch).contains(r#""fontFamily":"Atkinson""#));
    }

    #[test]
    fn carries_letter_spacing_inherited_and_overridden_per_run() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let (batch, _) = commit(
            &mut host,
            r#"[["c",1,"RCTView",{}],["c",3,"RCTText",{"fontSize":13,"letterSpacing":1.82}],
            ["c",5,"RCTRawText",{"text":"RA"}],["c",7,"RCTText",{"letterSpacing":0.5}],
            ["c",9,"RCTRawText",{"text":"DAR"}],["c",11,"OrbitTextInput",{"fontSize":13,"letterSpacing":1.82,"text":"RADAR"}],
            ["k",7,[9]],["k",3,[5,7]],["k",1,[3,11]],["r",1]]"#,
        );
        let spacings = |payload: &[u8]| {
            let int =
                |at: usize| i32::from_le_bytes(payload[at..at + 4].try_into().unwrap()) as usize;
            let mut at = 16 + 5;
            let runs = int(at);
            at += 4;
            let mut out = Vec::new();
            for _ in 0..runs {
                at += 12;
                let family = int(at);
                at += 4 + family;
                out.push(f32::from_le_bytes(payload[at..at + 4].try_into().unwrap()));
                at += 4;
                at += 4 + int(at);
            }
            out
        };
        let texts: Vec<Vec<f32>> = text_payloads(&batch).iter().map(|p| spacings(p)).collect();
        assert!(texts.contains(&vec![1.82, 0.5]), "{texts:?}");

        let (input, _) = host.encode_text(11).unwrap();
        let input_spacing = f32::from_le_bytes(input[25..29].try_into().unwrap());
        assert_eq!(input_spacing, 1.82);
    }

    /// A chain of `depth` nested views, `extra` ops appended before the root.
    fn chain(depth: usize, extra: &str) -> String {
        let mut ops = String::from("[");
        for i in 1..=depth {
            ops.push_str(&format!(r#"["c",{},"RCTView",{{"padding":1}}],"#, i * 2));
        }
        for i in 1..depth {
            ops.push_str(&format!(r#"["k",{},[{}]],"#, i * 2, i * 2 + 2));
        }
        ops.push_str(extra);
        ops.push_str(r#"["r",2]]"#);
        ops
    }

    #[test]
    fn refuses_views_nested_deeper_than_the_bound_before_layout() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let mut out = Vec::new();
        assert!(host
            .commit(chain(MAX_DEPTH, "").as_bytes(), &mut out)
            .is_ok());
        let mut host = Host::default();
        let mut out = Vec::new();
        let error = host
            .commit(chain(MAX_DEPTH + 1, "").as_bytes(), &mut out)
            .unwrap_err();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
        assert!(out.is_empty());
        // Text runs are not laid out: a deep chain of them does not count.
        let mut ops = chain(MAX_DEPTH - 1, "");
        ops.truncate(ops.len() - r#"["r",2]]"#.len());
        let last = MAX_DEPTH * 2 - 2;
        ops.push_str(&format!(
            r#"["c",9001,"RCTText",{{}}],["c",9003,"RCTVirtualText",{{}}],["c",9005,"RCTRawText",{{"text":"x"}}],["k",9003,[9005]],["k",9001,[9003]],["k",{last},[9001]],["r",2]]"#
        ));
        let mut host = Host::default();
        assert!(host.commit(ops.as_bytes(), &mut Vec::new()).is_ok());
    }

    #[test]
    fn refuses_a_cycle_and_counts_a_moved_view_where_it_is() {
        // 2 → 4 → 6 → 2: the walk taffy would do never ends.
        let mut host = Host::default();
        let error = host
            .commit(chain(3, r#"["k",6,[2]],"#).as_bytes(), &mut Vec::new())
            .unwrap_err();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
        // A view listed under a second parent moves there, as taffy moves it:
        // the deepest one of a chain of MAX_DEPTH, moved under the root.
        let mut host = Host::default();
        let moved = chain(MAX_DEPTH, &format!(r#"["k",2,[4,{}]],"#, MAX_DEPTH * 2));
        assert!(host.commit(moved.as_bytes(), &mut Vec::new()).is_ok());
        let deeper = chain(
            MAX_DEPTH + 1,
            &format!(r#"["k",2,[4,{}]],"#, MAX_DEPTH * 2 + 2),
        );
        assert!(Host::default()
            .commit(deeper.as_bytes(), &mut Vec::new())
            .is_ok());
        let error = Host::default()
            .commit(chain(MAX_DEPTH + 1, "").as_bytes(), &mut Vec::new())
            .unwrap_err();
        assert!(error.starts_with("E_ORBIT_TREE_TOO_DEEP: "), "{error}");
    }

    #[test]
    fn creating_a_tag_it_holds_replaces_that_node() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let ops = r#"[["c",1,"RCTView",{}],["c",3,"RCTView",{"height":20}],["k",1,[3]],["r",1]]"#;
        commit(&mut host, ops);
        let before = host.tree.total_node_count();
        // A refused batch sent again: the same creates and children.
        let (_, info) = commit(
            &mut host,
            r#"[["c",3,"RCTView",{"height":30}],["k",1,[3]]]"#,
        );
        assert_eq!(host.tree.total_node_count(), before);
        assert!(info.deleted.is_empty());
        assert_eq!(host.frames(&[3]), vec![Some([0.0, 0.0, 300.0, 30.0])]);
    }

    #[test]
    fn a_drawing_value_it_cannot_read_costs_that_shape_not_the_commit() {
        let mut host = Host::default();
        host.set_viewport(300.0, 600.0);
        let ops = r#"[["c",1,"RCTView",{}],["c",3,"OrbitVector",{"width":100,"height":50,"vector":{"color":-16777216,"root":
            {"t":"svg","a":{"viewBox":"0 0 100 50"},"c":[
              {"t":"rect","a":{"width":"40","height":"NaN"},"c":[]},
              {"t":"g","a":{"transform":")("},"c":[]},
              {"t":"rect","a":{"width":"40","height":"20"},"c":[]}]}}}],["k",1,[3]],["r",1]]"#;
        let (out, info) = commit(&mut host, ops);
        assert!(codes(&out).contains(&OP_VECTOR));
        assert_eq!(info.warnings.len(), 1);
        assert!(info.warnings[0].starts_with("E_ORBIT_SVG_VALUE: "));
        // A patch too.
        let (_, info) = commit(
            &mut host,
            r#"[["u",3,{"vector":{"root":{"t":"svg","c":[{"t":"path","a":{"d":"M0 0 L1 NaN"}}]}}}]]"#,
        );
        assert_eq!(info.warnings.len(), 1);
        let json = info_json(&info, 0);
        assert!(
            json.contains(r#""warnings":["E_ORBIT_SVG_VALUE: "#),
            "{json}"
        );
    }

    #[test]
    fn a_panic_never_leaves_an_exported_function() {
        assert_eq!(guarded(|| 7, || panic!("boom")), 7);
        assert_eq!(guarded(|| 7, || 3), 3);
        assert!(unsafe { items::<u8>(std::ptr::null(), 4) }.is_empty());
        // The C ABI with nothing to read and nothing to tick.
        let mut out = OrbitBuf {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        };
        let code = unsafe { orbit_layout(std::ptr::null(), 0, &mut out) };
        assert_eq!(code, 1);
        unsafe { orbit_buf_free(out) };
        let mut out = OrbitBuf {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        };
        let active =
            unsafe { orbit_motion_tick(0, std::ptr::null(), std::ptr::null(), 0, &mut out) };
        assert_eq!(active, 0);
        unsafe { orbit_buf_free(out) };
        unsafe { orbit_motion_interpolate(1, 2, std::ptr::null(), std::ptr::null(), 0) };
        unsafe { orbit_motion_frames(1, std::ptr::null(), 0, 1.0, false) };
        orbit_motion_dispose(1);
    }
}
