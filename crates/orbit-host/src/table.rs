//! `<table>`: each row is a grid, and every row of a table has the same
//! columns, as wide as their cells ask. CSS's automatic layout: the room is
//! shared by how wide each column would like to be, and none is narrower than
//! the longest word it holds.

use serde_json::{Map, Value};
use taffy::prelude::*;
use taffy::style::{MaxTrackSizingFunction, MinTrackSizingFunction};

use crate::{num, percent};

/// As many columns as a table may have.
const MOST: usize = 1000;

#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    Table,
    Row,
    Cell,
}

pub fn part(props: &Map<String, Value>) -> Option<Part> {
    match props.get("table").and_then(Value::as_str)? {
        "table" => Some(Part::Table),
        "row" => Some(Part::Row),
        "cell" => Some(Part::Cell),
        _ => None,
    }
}

pub fn span(props: &Map<String, Value>) -> usize {
    let said = props.get("colspan").and_then(num).unwrap_or(1.0);
    (said as usize).clamp(1, MOST)
}

/// A row lays its cells out; a cell is as wide as its column, and at least as
/// high as it says.
pub fn apply(props: &Map<String, Value>, s: &mut Style) {
    match part(props) {
        Some(Part::Row) if s.display != Display::None => {
            s.display = Display::Grid;
            s.grid_auto_columns = vec![auto()];
        }
        Some(Part::Cell) => {
            s.size.width = Dimension::auto();
            if let Some(high) = props.get("height").and_then(num) {
                s.size.height = Dimension::auto();
                s.min_size.height = LengthPercentageAuto::length(high);
            }
            s.grid_column = taffy::geometry::Line {
                start: GridPlacement::from_span(span(props) as u16),
                end: GridPlacement::Auto,
            };
        }
        _ => {}
    }
}

/// How wide a cell is at least and at most, without the width it says.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Extent {
    pub min: f32,
    pub max: f32,
}

#[derive(Clone, Copy, Default)]
struct Column {
    extent: Extent,
    fixed: Option<f32>,
    share: Option<f32>,
}

#[derive(Default)]
pub struct Columns(Vec<Column>);

impl Columns {
    fn grow(&mut self, to: usize) {
        if self.0.len() < to {
            self.0.resize(to, Column::default());
        }
    }

    /// The cells of one column, before the wider ones.
    pub fn single(&mut self, at: usize, cell: Extent, props: &Map<String, Value>) {
        if at >= MOST {
            return;
        }
        self.grow(at + 1);
        let column = &mut self.0[at];
        column.extent.min = column.extent.min.max(cell.min);
        column.extent.max = column.extent.max.max(cell.max);
        let said = props.get("width");
        if let Some(dp) = said.and_then(num) {
            column.fixed = Some(column.fixed.unwrap_or(0.0).max(dp));
        } else if let Some(p) = said.and_then(Value::as_str).and_then(percent) {
            column.share = Some(column.share.unwrap_or(0.0).max(p));
        }
    }

    /// A cell over several columns: what they lack is shared among them.
    pub fn spanning(&mut self, at: usize, span: usize, cell: Extent) {
        let end = (at + span).min(MOST);
        if at >= end {
            return;
        }
        self.grow(end);
        let over = &mut self.0[at..end];
        let each = over.len() as f32;
        let have: f32 = over.iter().map(|c| c.extent.min).sum();
        let liked: f32 = over.iter().map(|c| c.extent.max).sum();
        for column in over {
            column.extent.min += (cell.min - have).max(0.0) / each;
            column.extent.max += (cell.max - liked).max(0.0) / each;
        }
    }

    pub fn tracks(&self) -> Vec<GridTemplateComponent<String>> {
        // Columns that all say a width share the room as if none did.
        let shares = self.0.iter().any(|c| c.fixed.is_none());
        self.0
            .iter()
            .map(|column| {
                let Extent { min, max } = column.extent;
                let least = MinTrackSizingFunction::length(min);
                let wide = column.fixed.map(|dp| dp.max(min));
                let most = match (wide, column.share) {
                    (Some(dp), _) if shares => {
                        return GridTemplateComponent::from_length(dp);
                    }
                    // `w-full`: all the others leave.
                    (None, Some(p)) if p >= 100.0 => MaxTrackSizingFunction::fr(1e6),
                    (None, Some(p)) => MaxTrackSizingFunction::percent(p / 100.0),
                    (wide, _) => MaxTrackSizingFunction::fr(wide.unwrap_or(max).max(1.0)),
                };
                GridTemplateComponent::Single(minmax(least, most))
            })
            .collect()
    }
}
