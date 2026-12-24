//! CSS grid: the values `src/grid.ts` writes, as taffy takes them.

use serde_json::{Map, Value};
use taffy::prelude::*;
use taffy::style::{GridTemplateComponent, MaxTrackSizingFunction, MinTrackSizingFunction};

use crate::{align, percent};

/// A size with a unit taffy resolves by itself.
fn fixed(s: &str) -> Option<LengthPercentage> {
    if s.ends_with('%') {
        return percent(s).map(|p| LengthPercentage::percent(p / 100.0));
    }
    let dp = s.parse::<f32>().ok().filter(|dp| dp.is_finite())?;
    Some(LengthPercentage::length(dp.max(0.0)))
}

fn least(s: &str) -> Option<MinTrackSizingFunction> {
    Some(match s {
        "auto" => MinTrackSizingFunction::auto(),
        "min-content" => MinTrackSizingFunction::min_content(),
        "max-content" => MinTrackSizingFunction::max_content(),
        _ => fixed(s)?.into(),
    })
}

fn most(s: &str) -> Option<MaxTrackSizingFunction> {
    if let Some(share) = s.strip_suffix("fr") {
        let share = share
            .parse::<f32>()
            .ok()
            .filter(|share| share.is_finite())?;
        return Some(MaxTrackSizingFunction::fr(share.max(0.0)));
    }
    Some(match s {
        "auto" => MaxTrackSizingFunction::auto(),
        "min-content" => MaxTrackSizingFunction::min_content(),
        "max-content" => MaxTrackSizingFunction::max_content(),
        _ => fixed(s)?.into(),
    })
}

fn inside<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')
}

fn track(s: &str) -> Option<TrackSizingFunction> {
    if let Some(range) = inside(s, "minmax") {
        let (a, b) = range.split_once(',')?;
        return Some(minmax(least(a)?, most(b)?));
    }
    if let Some(limit) = inside(s, "fit-content") {
        return Some(fit_content(fixed(limit)?));
    }
    // A share alone does not go under its content: `auto` is its least.
    let min = if s.ends_with("fr") {
        MinTrackSizingFunction::auto()
    } else {
        least(s)?
    };
    Some(minmax(min, most(s)?))
}

fn template(v: Option<&Value>) -> Vec<GridTemplateComponent<String>> {
    let said = v.and_then(Value::as_str).unwrap_or("");
    let read = |part: &str| {
        for (name, kind) in [
            ("auto-fill", RepetitionCount::AutoFill),
            ("auto-fit", RepetitionCount::AutoFit),
        ] {
            if let Some(list) = inside(part, name) {
                let list = list.split('|').map(track).collect::<Option<Vec<_>>>()?;
                return Some(repeat(kind, list));
            }
        }
        track(part).map(GridTemplateComponent::Single)
    };
    let list = said
        .split_whitespace()
        .map(read)
        .collect::<Option<Vec<_>>>();
    let list = list.unwrap_or_default();
    // What fills the room is counted from the sizes of all, as in CSS: a
    // track sized by its content makes the whole list invalid.
    let counted = |c: &GridTemplateComponent<String>| match c {
        GridTemplateComponent::Single(track) => track.has_fixed_component(),
        GridTemplateComponent::Repeat(repeat) => repeat
            .tracks
            .iter()
            .all(TrackSizingFunction::has_fixed_component),
    };
    let filling = list.iter().filter(|c| c.is_auto_repetition()).count();
    if filling > 1 || (filling == 1 && !list.iter().all(counted)) {
        return Vec::new();
    }
    list
}

fn placement(v: Option<&Value>) -> GridPlacement<String> {
    let said = v.and_then(Value::as_str).unwrap_or("auto");
    if let Some(count) = said.strip_prefix("span ") {
        return count
            .parse()
            .ok()
            .filter(|count| *count > 0)
            .map_or(GridPlacement::Auto, GridPlacement::Span);
    }
    match said.parse::<i16>() {
        Ok(at) if at != 0 => line(at),
        _ => GridPlacement::Auto,
    }
}

/// What `props` say of a node as a grid, and as an item of one.
pub fn apply(props: &Map<String, Value>, s: &mut Style<String>) {
    if let Some(v) = props.get("alignContent").and_then(Value::as_str) {
        s.align_content = match v {
            "flex-start" => AlignContent::FLEX_START,
            "flex-end" => AlignContent::FLEX_END,
            "center" => AlignContent::CENTER,
            "stretch" => AlignContent::STRETCH,
            "space-between" => AlignContent::SPACE_BETWEEN,
            "space-around" => AlignContent::SPACE_AROUND,
            "space-evenly" => AlignContent::SPACE_EVENLY,
            _ => AlignContent::NORMAL,
        };
    }
    s.justify_self = props.get("justifySelf").and_then(align);
    let side = |key: &str| placement(props.get(key));
    s.grid_column = Line {
        start: side("gridColumnStart"),
        end: side("gridColumnEnd"),
    };
    s.grid_row = Line {
        start: side("gridRowStart"),
        end: side("gridRowEnd"),
    };
    if s.display != Display::Grid {
        return;
    }
    if let Some(v) = props.get("justifyItems").and_then(align) {
        s.justify_items = v;
    }
    s.grid_template_columns = template(props.get("gridTemplateColumns"));
    s.grid_template_rows = template(props.get("gridTemplateRows"));
    let auto = |key: &str| {
        let said = props.get(key).and_then(Value::as_str).unwrap_or("");
        let list = said.split_whitespace().map(track).collect::<Option<_>>();
        list.unwrap_or_default()
    };
    s.grid_auto_columns = auto("gridAutoColumns");
    s.grid_auto_rows = auto("gridAutoRows");
    let flow = props.get("gridAutoFlow").and_then(Value::as_str);
    s.grid_auto_flow = match flow.unwrap_or("row") {
        "column" => GridAutoFlow::Column,
        "dense" | "row dense" => GridAutoFlow::RowDense,
        "column dense" => GridAutoFlow::ColumnDense,
        _ => GridAutoFlow::Row,
    };
}
