//! A box's linear gradient, as orbit-host sends it (OP_GRADIENT): its colours
//! already mixed by src/gradient.ts, placed along CSS's gradient line.

use vello::kurbo::{Point, Vec2};
use vello::peniko::color::DynamicColor;
use vello::peniko::{Color, ColorStop, Gradient};

enum Towards {
    /// Clockwise from straight up, in radians.
    Angle(f64),
    /// `to bottom right` is (1, 1).
    Corner(f64, f64),
}

pub struct Ramp {
    towards: Towards,
    /// Each colour (ARGB) and where it is, as a share of the line.
    stops: Vec<(u32, f32)>,
}

impl Ramp {
    /// `None` for fewer than two colours: the box has no gradient any more.
    pub fn new(angle: f32, corner: (i8, i8), stops: Vec<(u32, f32)>) -> Option<Ramp> {
        let towards = if corner.0 != 0 && corner.1 != 0 {
            Towards::Corner(f64::from(corner.0), f64::from(corner.1))
        } else {
            Towards::Angle(f64::from(angle).to_radians())
        };
        (stops.len() > 1).then_some(Ramp { towards, stops })
    }

    /// Over a box of this size, from its own corner.
    pub fn over(&self, w: f64, h: f64) -> Gradient {
        let way = match self.towards {
            Towards::Angle(angle) => Vec2::new(angle.sin(), -angle.cos()),
            // The other two corners are of the colour half way.
            Towards::Corner(x, y) => Vec2::new(x * h, y * w) / w.hypot(h).max(f64::EPSILON),
        };
        let long = (w * way.x).abs() + (h * way.y).abs();
        let start = Point::new(w / 2.0, h / 2.0) - way * (long / 2.0);
        let stops: Vec<ColorStop> = self
            .stops
            .iter()
            .map(|(argb, at)| {
                let [a, r, g, b] = argb.to_be_bytes();
                ColorStop {
                    offset: *at,
                    color: DynamicColor::from_alpha_color(Color::from_rgba8(r, g, b, a)),
                }
            })
            .collect();
        Gradient::new_linear(start, start + way * long).with_stops(stops.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::peniko::GradientKind;

    fn line(gradient: &Gradient) -> [f64; 4] {
        let GradientKind::Linear(line) = &gradient.kind else {
            panic!("not a line");
        };
        [line.start.x, line.start.y, line.end.x, line.end.y].map(|v| (v * 100.0).round() / 100.0)
    }

    fn over(angle: f32, corner: (i8, i8)) -> [f64; 4] {
        let ramp = Ramp::new(angle, corner, vec![(0xff00_0000, 0.0), (0xffff_ffff, 1.0)]).unwrap();
        line(&ramp.over(100.0, 50.0))
    }

    #[test]
    fn a_line_crosses_the_box_as_in_css() {
        assert_eq!(over(90.0, (0, 0)), [0.0, 25.0, 100.0, 25.0]);
        assert_eq!(over(180.0, (0, 0)), [50.0, 0.0, 50.0, 50.0]);
        assert_eq!(over(45.0, (0, 0)), [12.5, 62.5, 87.5, -12.5]);
        // To a corner: the two others are half way.
        let [x0, y0, x1, y1] = over(0.0, (1, 1));
        let (way, middle) = ((x1 - x0, y1 - y0), (100.0 - 50.0, 0.0 - 25.0));
        assert!((way.0 * middle.0 + way.1 * middle.1).abs() < 1.0);
    }

    #[test]
    fn one_colour_is_no_gradient() {
        assert!(Ramp::new(90.0, (0, 0), vec![(0xff00_0000, 0.0)]).is_none());
    }
}
