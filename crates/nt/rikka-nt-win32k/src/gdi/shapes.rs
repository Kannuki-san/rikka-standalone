use rikka_types::Point as Spot;
use rikka_vector::{Path, Verb};

use crate::geometry::{Point, Rect};

pub(crate) fn line(from: Point, to: Point, mut visit: impl FnMut(Point)) {
    let (width, height) = ((to.x - from.x).abs(), (to.y - from.y).abs());
    let (step_x, step_y) = ((to.x - from.x).signum(), (to.y - from.y).signum());
    let mut error = width - height;
    let mut at = from;
    while at != to {
        visit(at);
        let doubled = error * 2;
        if doubled > -height {
            error -= height;
            at.x += step_x;
        }
        if doubled < width {
            error += width;
            at.y += step_y;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FillRule {
    Alternate,
    Winding,
}

impl FillRule {
    pub(crate) fn from_mode(mode: u32) -> Self {
        const WINDING: u32 = 2;
        if mode == WINDING {
            Self::Winding
        } else {
            Self::Alternate
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Contour {
    pub(crate) points: Vec<Spot>,
    pub(crate) is_closed: bool,
}

pub(crate) fn spot(point: Point) -> Spot {
    Spot::new(point.x as f32, point.y as f32)
}

fn flatten_cubic(from: Spot, curve: [Spot; 3], points: &mut Vec<Spot>) {
    const MOST: f32 = 96.0;
    const REACH: f32 = 1.5;
    let [first, second, last] = curve;
    let bend = |a: f32, b: f32, c: f32| (a - 2.0 * b + c).abs();
    let bent = bend(from.x, first.x, second.x)
        .max(bend(from.y, first.y, second.y))
        .max(bend(first.x, second.x, last.x))
        .max(bend(first.y, second.y, last.y));
    let steps = (bent * REACH).sqrt().ceil().clamp(1.0, MOST) as u32;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        let s = 1.0 - t;
        let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
        let mix = |of: fn(Spot) -> f32| {
            weights[0] * of(from)
                + weights[1] * of(first)
                + weights[2] * of(second)
                + weights[3] * of(last)
        };
        points.push(Spot::new(mix(|spot| spot.x), mix(|spot| spot.y)));
    }
}

fn raised(from: Spot, control: Spot, to: Spot) -> [Spot; 3] {
    let toward = |end: Spot| {
        Spot::new(
            end.x + (control.x - end.x) * 2.0 / 3.0,
            end.y + (control.y - end.y) * 2.0 / 3.0,
        )
    };
    [toward(from), toward(to), to]
}

pub(crate) fn contours(path: &Path) -> Vec<Contour> {
    let mut contours: Vec<Contour> = Vec::new();
    let mut points = path.points().iter().copied();
    let mut next = || points.next().unwrap_or(Spot::ZERO);
    for verb in path.verbs() {
        if *verb == Verb::Move {
            contours.push(Contour {
                points: vec![next()],
                is_closed: false,
            });
            continue;
        }
        let is_over = contours.last().is_none_or(|contour| contour.is_closed);
        if is_over && *verb != Verb::Close {
            let start = contours
                .last()
                .and_then(|contour| contour.points.first().copied());
            contours.push(Contour {
                points: start.into_iter().collect(),
                is_closed: false,
            });
        }
        let Some(contour) = contours.last_mut() else {
            continue;
        };
        let from = contour.points.last().copied().unwrap_or(Spot::ZERO);
        match verb {
            Verb::Line => contour.points.push(next()),
            Verb::Quad => {
                let (control, to) = (next(), next());
                flatten_cubic(from, raised(from, control, to), &mut contour.points);
            }
            Verb::Cubic => {
                let curve = [next(), next(), next()];
                flatten_cubic(from, curve, &mut contour.points);
            }
            Verb::Close => contour.is_closed = true,
            Verb::Move => {}
        }
    }
    contours
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    top: f64,
    bottom: f64,
    x: f64,
    slope: f64,
    direction: i32,
}

impl Edge {
    fn new(from: Spot, to: Spot) -> Option<Self> {
        let (first, last) = (f64::from(from.y), f64::from(to.y));
        if first == last || !(first.is_finite() && last.is_finite()) {
            return None;
        }
        let slope = (f64::from(to.x) - f64::from(from.x)) / (last - first);
        let (top, bottom, x, direction) = if first < last {
            (first, last, from.x, 1)
        } else {
            (last, first, to.x, -1)
        };
        Some(Self {
            top,
            bottom,
            x: x.into(),
            slope,
            direction,
        })
    }

    fn crossing(&self, y: f64) -> f64 {
        self.x + (y - self.top) * self.slope
    }
}

pub(crate) fn runs(contours: &[Contour], rule: FillRule, rows: (i32, i32)) -> Vec<Rect> {
    const MIDDLE: f64 = 0.5;
    let mut edges: Vec<Edge> = contours
        .iter()
        .flat_map(|contour| {
            let points = &contour.points;
            let next = points.iter().cycle().skip(1);
            points
                .iter()
                .zip(next)
                .filter_map(|(from, to)| Edge::new(*from, *to))
        })
        .collect();
    edges.sort_by(|a, b| a.top.total_cmp(&b.top));
    let (Some(first), Some(last)) = (
        edges.first().map(|edge| edge.top),
        edges.iter().map(|edge| edge.bottom).max_by(f64::total_cmp),
    ) else {
        return Vec::new();
    };
    let start = (first.floor() as i32).max(rows.0);
    let end = (last.ceil() as i32).min(rows.1);
    let mut runs = Vec::new();
    let mut waiting = edges.into_iter().peekable();
    let mut active: Vec<Edge> = Vec::new();
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for y in start..end {
        let middle = f64::from(y) + MIDDLE;
        while let Some(edge) = waiting.next_if(|edge| edge.top <= middle) {
            active.push(edge);
        }
        active.retain(|edge| edge.bottom > middle);
        crossings.clear();
        crossings.extend(
            active
                .iter()
                .map(|edge| (edge.crossing(middle), edge.direction)),
        );
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += match rule {
                FillRule::Alternate => 1,
                FillRule::Winding => pair[0].1,
            };
            let is_inside = match rule {
                FillRule::Alternate => winding % 2 == 1,
                FillRule::Winding => winding != 0,
            };
            if !is_inside {
                continue;
            }
            let left = (pair[0].0 - MIDDLE).ceil() as i32;
            let right = (pair[1].0 - MIDDLE).ceil() as i32;
            match runs.last_mut() {
                Some(Rect {
                    top, right: end, ..
                }) if *top == y && *end >= left => *end = right.max(*end),
                _ if left < right => runs.push(Rect::new(left, y, right, y + 1)),
                _ => {}
            }
        }
    }
    runs
}

pub(crate) const ALL_ROWS: (i32, i32) = (i32::MIN / 2, i32::MAX / 2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Turn {
    #[default]
    CounterClockwise,
    Clockwise,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Ellipse {
    middle: (f64, f64),
    radii: (f64, f64),
}

impl Ellipse {
    pub(crate) fn within(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            middle: ((left + right) / 2.0, (top + bottom) / 2.0),
            radii: ((right - left).abs() / 2.0, (bottom - top).abs() / 2.0),
        }
    }

    pub(crate) fn around(x: f64, y: f64, radius: f64) -> Self {
        Self {
            middle: (x, y),
            radii: (radius, radius),
        }
    }

    pub(crate) fn middle(&self) -> Spot {
        Spot::new(self.middle.0 as f32, self.middle.1 as f32)
    }

    pub(crate) fn angle_of(&self, x: f64, y: f64) -> f64 {
        let along = |value: f64, middle: f64, radius: f64| (value - middle) / radius.max(1e-6);
        let (x, y) = (
            along(x, self.middle.0, self.radii.0),
            along(y, self.middle.1, self.radii.1),
        );
        (-y).atan2(x)
    }

    pub(crate) fn at(&self, angle: f64) -> Spot {
        Spot::new(
            (self.middle.0 + self.radii.0 * angle.cos()) as f32,
            (self.middle.1 - self.radii.1 * angle.sin()) as f32,
        )
    }

    pub(crate) fn follow(&self, path: &mut Path, start: f64, sweep: f64) {
        use std::f64::consts::FRAC_PI_2;
        let pieces = (sweep.abs() / FRAC_PI_2).ceil().max(1.0) as u32;
        let step = sweep / f64::from(pieces);
        let reach = 4.0 / 3.0 * (step / 4.0).tan();
        let tangent = |angle: f64, by: f64| {
            let at = self.at(angle);
            Spot::new(
                at.x - (self.radii.0 * angle.sin() * by) as f32,
                at.y - (self.radii.1 * angle.cos() * by) as f32,
            )
        };
        for piece in 0..pieces {
            let from = start + step * f64::from(piece);
            let to = from + step;
            path.cubic_to(tangent(from, reach), tangent(to, -reach), self.at(to));
        }
    }

    pub(crate) fn outline(&self) -> Path {
        let mut path = Path::new();
        path.move_to(self.at(0.0));
        self.follow(&mut path, 0.0, std::f64::consts::TAU);
        path.close();
        path
    }
}

pub(crate) fn sweep(start: f64, end: f64, turn: Turn) -> f64 {
    use std::f64::consts::TAU;
    let way = match turn {
        Turn::CounterClockwise => (end - start).rem_euclid(TAU),
        Turn::Clockwise => -(start - end).rem_euclid(TAU),
    };
    if way == 0.0 {
        if turn == Turn::Clockwise { -TAU } else { TAU }
    } else {
        way
    }
}

pub(crate) fn round_rect(bounds: Rect, width: i32, height: i32) -> Path {
    use std::f64::consts::FRAC_PI_2;
    let (width, height) = (
        f64::from(width.abs().min(bounds.width())),
        f64::from(height.abs().min(bounds.height())),
    );
    let (left, top) = (f64::from(bounds.left), f64::from(bounds.top));
    let (right, bottom) = (f64::from(bounds.right), f64::from(bounds.bottom));
    let corners = [
        (right - width, top),
        (left, top),
        (left, bottom - height),
        (right - width, bottom - height),
    ];
    let mut path = Path::new();
    for (quarter, (x, y)) in corners.into_iter().enumerate() {
        let corner = Ellipse::within(x, y, x + width, y + height);
        let start = FRAC_PI_2 * quarter as f64;
        if quarter == 0 {
            path.move_to(corner.at(start));
        } else {
            path.line_to(corner.at(start));
        }
        corner.follow(&mut path, start, FRAC_PI_2);
    }
    path.close();
    path
}

pub(crate) fn polyline(points: &[Point], is_closed: bool) -> Path {
    let mut path = Path::new();
    if let Some((first, rest)) = points.split_first() {
        path.move_to(spot(*first));
        for point in rest {
            path.line_to(spot(*point));
        }
        if is_closed {
            path.close();
        }
    }
    path
}

pub(crate) fn curves(points: &[Point]) -> Path {
    let mut path = Path::new();
    if let Some((first, rest)) = points.split_first() {
        path.move_to(spot(*first));
        for [first, second, last] in rest.as_chunks::<3>().0 {
            path.cubic_to(spot(*first), spot(*second), spot(*last));
        }
    }
    path
}

pub(crate) fn append(to: &mut Path, path: &Path, joins: bool) {
    let mut points = path.points().iter().copied();
    let mut next = || points.next().unwrap_or(Spot::ZERO);
    let mut is_joined = !joins;
    for verb in path.verbs() {
        match verb {
            Verb::Move => {
                let start = next();
                let goes_on =
                    to.verbs().last() != Some(&Verb::Close) && to.current() == Some(start);
                if is_joined || !goes_on {
                    to.move_to(start);
                }
                is_joined = true;
            }
            Verb::Line => to.line_to(next()),
            Verb::Quad => {
                let (control, end) = (next(), next());
                to.quad_to(control, end);
            }
            Verb::Cubic => {
                let (first, second, end) = (next(), next(), next());
                to.cubic_to(first, second, end);
            }
            Verb::Close => to.close(),
        }
    }
}
