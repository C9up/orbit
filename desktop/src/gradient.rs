//! A box's linear gradient (src/gradient.ts), as CSS lays its line out.

use serde_json::Value;
use vello::kurbo::{Point, Vec2};
use vello::peniko::color::{ColorSpaceTag, DynamicColor};
use vello::peniko::{Color, ColorStop, Extend, Gradient};

enum Towards {
    /// Clockwise from straight up, in radians.
    Angle(f64),
    Corner(f64, f64),
}

pub struct Ramp {
    towards: Towards,
    oklab: bool,
    repeats: bool,
    /// Each colour, and where it is: a share of the line, and dp past it.
    stops: Vec<(Color, Option<(f64, f64)>)>,
}

impl Ramp {
    /// `None` for `{}`: it has none any more.
    pub fn read(said: &Value) -> Option<Ramp> {
        let towards = match said.get("corner") {
            Some(corner) => Towards::Corner(corner.get(0)?.as_f64()?, corner.get(1)?.as_f64()?),
            None => Towards::Angle(said.get("angle")?.as_f64()?.to_radians()),
        };
        let mut stops = Vec::new();
        for stop in said.get("stops")?.as_array()? {
            let at = stop
                .get(1)
                .and_then(|at| Some((at.get(0)?.as_f64()?, at.get(1)?.as_f64()?)));
            let [a, r, g, b] = orbit_host::color(stop.get(0)?)?.to_be_bytes();
            stops.push((Color::from_rgba8(r, g, b, a), at));
        }
        let says = |name: &str| said.get(name).and_then(Value::as_bool) == Some(true);
        (stops.len() > 1).then(|| Ramp {
            towards,
            oklab: says("oklab"),
            repeats: says("repeats"),
            stops,
        })
    }

    /// Over a box of this size, from its own corner.
    pub fn over(&self, w: f64, h: f64) -> Gradient {
        let way = match self.towards {
            Towards::Angle(angle) => Vec2::new(angle.sin(), -angle.cos()),
            // The other two corners are of the colour half way.
            Towards::Corner(x, y) => Vec2::new(x * h, y * w) / w.hypot(h).max(f64::EPSILON),
        };
        let long = (w * way.x).abs() + (h * way.y).abs();
        let places = self.places(long);
        let (first, last) = (places[0], places[places.len() - 1]);
        // The line runs from the first colour to the last: the pad, or the
        // repeat, does the rest.
        let span = (last - first).max(1e-6);
        let start = Point::new(w / 2.0, h / 2.0) - way * (long / 2.0);
        let mut gradient = Gradient::new_linear(
            start + way * (long * first),
            start + way * (long * (first + span)),
        );
        let stops: Vec<ColorStop> = self
            .stops
            .iter()
            .zip(&places)
            .map(|((color, _), at)| ColorStop {
                offset: ((at - first) / span) as f32,
                color: DynamicColor::from_alpha_color(*color),
            })
            .collect();
        gradient = gradient.with_stops(stops.as_slice());
        if self.oklab {
            gradient.interpolation_cs = ColorSpaceTag::Oklab;
        }
        if self.repeats {
            gradient.extend = Extend::Repeat;
        }
        gradient
    }

    /// Where each colour is, as a share of a line this long: none before the
    /// one it follows, and those that do not say spread between the others.
    fn places(&self, long: f64) -> Vec<f64> {
        let mut places: Vec<Option<f64>> = self
            .stops
            .iter()
            .map(|(_, at)| at.map(|(share, dp)| share + dp / long.max(f64::EPSILON)))
            .collect();
        let last = places.len() - 1;
        places[0].get_or_insert(0.0);
        places[last].get_or_insert(1.0);
        let mut out: Vec<f64> = Vec::with_capacity(places.len());
        let mut least = f64::NEG_INFINITY;
        for i in 0..places.len() {
            let at = places[i].unwrap_or_else(|| {
                let ahead = (i..places.len()).find(|j| places[*j].is_some());
                let ahead = ahead.unwrap_or(last);
                let to = places[ahead].unwrap_or(1.0).max(least);
                least + (to - least) / (ahead - i + 1) as f64
            });
            least = at.max(least);
            out.push(least);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::peniko::GradientKind;

    fn ramp(said: &str) -> Ramp {
        let said = serde_json::from_str(said).unwrap();
        Ramp::read(&said).unwrap()
    }

    fn line(gradient: &Gradient) -> [f64; 4] {
        let GradientKind::Linear(line) = &gradient.kind else {
            panic!("not a line");
        };
        [line.start.x, line.start.y, line.end.x, line.end.y].map(|v| (v * 100.0).round() / 100.0)
    }

    #[test]
    fn a_line_crosses_the_box_as_in_css() {
        let to = |towards: &str| ramp(&format!(r#"{{{towards},"stops":[[-1],[-1]]}}"#));
        let over = |towards: &str| line(&to(towards).over(100.0, 50.0));
        assert_eq!(over(r#""angle":90"#), [0.0, 25.0, 100.0, 25.0]);
        assert_eq!(over(r#""angle":180"#), [50.0, 0.0, 50.0, 50.0]);
        assert_eq!(over(r#""angle":45"#), [12.5, 62.5, 87.5, -12.5]);
        // To a corner: the two others are half way.
        let [x0, y0, x1, y1] = over(r#""corner":[1,1]"#);
        let (way, middle) = ((x1 - x0, y1 - y0), (100.0 - 50.0, 0.0 - 25.0));
        assert!((way.0 * middle.0 + way.1 * middle.1).abs() < 1.0);
    }

    #[test]
    fn colours_that_say_no_place_spread_out() {
        let places =
            |stops: &str| ramp(&format!(r#"{{"angle":90,"stops":[{stops}]}}"#)).places(200.0);
        assert_eq!(places(r#"[-1],[-1],[-1]"#), [0.0, 0.5, 1.0]);
        assert_eq!(places(r#"[-1,[0.2,0]],[-1],[-1],[-1,[0.8,0]]"#).len(), 4);
        assert_eq!(places(r#"[-1,[0,20]],[-1,[0.05,0]],[-1]"#), [0.1, 0.1, 1.0]);
    }

    #[test]
    fn a_repeat_is_as_long_as_its_colours() {
        let said = r#"{"angle":90,"repeats":true,"stops":[[-1,[0,0]],[-1,[0,8]]]}"#;
        let gradient = ramp(said).over(100.0, 10.0);
        assert_eq!(line(&gradient), [0.0, 5.0, 8.0, 5.0]);
        assert_eq!(gradient.extend, Extend::Repeat);
    }
}
