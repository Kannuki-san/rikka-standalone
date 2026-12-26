use rikka_types::Point;
use rikka_vector::{FillRule, Path, Verb};

/// A path as `dcomp.dll` hands it over.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub path: Path,
    pub rule: FillRule,
}

struct Numbers<'memory>(&'memory [u8]);

impl Numbers<'_> {
    const START: usize = 8;

    fn at(&self, index: usize) -> f32 {
        let start = Self::START + index * size_of::<f32>();
        let bytes = self.0.get(start..start + size_of::<f32>());
        bytes
            .and_then(|bytes| bytes.try_into().ok())
            .map_or(0.0, f32::from_le_bytes)
    }

    fn point(&self, index: usize) -> Point {
        Point::new(self.at(index * 2), self.at(index * 2 + 1))
    }
}

impl Outline {
    pub fn read(bytes: &[u8]) -> Self {
        const BEGIN: u8 = 0;
        const END: u8 = 1;
        const LINE: u8 = 2;
        const ARC: u8 = 3;
        const QUADRATIC: u8 = 4;
        const CUBIC: u8 = 5;
        let mut outline = Self::default();
        let mut rest = bytes;
        while let [piece, _, first, second, ..] = *rest {
            let len = match piece {
                BEGIN | LINE => 0x10,
                END => 8,
                ARC => 0x1c,
                QUADRATIC => 0x18,
                CUBIC => 0x20,
                _ => break,
            };
            let Some((own, others)) = rest.split_at_checked(len) else {
                break;
            };
            rest = others;
            let numbers = Numbers(own);
            let path = &mut outline.path;
            match piece {
                BEGIN => {
                    outline.rule = if first == 0 {
                        FillRule::EvenOdd
                    } else {
                        FillRule::NonZero
                    };
                    path.move_to(numbers.point(0));
                }
                END => {
                    if first != 0 {
                        path.close();
                    }
                }
                LINE => path.line_to(numbers.point(0)),
                ARC => {
                    let arc = Arc {
                        to: numbers.point(0),
                        radii: numbers.point(1),
                        turn: numbers.at(4).to_radians(),
                        is_clockwise: first != 0,
                        is_large: second != 0,
                    };
                    arc.add_to(path);
                }
                QUADRATIC => path.quad_to(numbers.point(0), numbers.point(1)),
                _ => path.cubic_to(numbers.point(0), numbers.point(1), numbers.point(2)),
            }
        }
        outline
    }

    /// Leaves only what lies between two shares of the length of the path,
    /// which may go on over its end.
    pub fn trim(&mut self, start: f32, end: f32) {
        self.path = trimmed(&self.path, start, end);
    }
}

struct Arc {
    to: Point,
    radii: Point,
    turn: f32,
    is_clockwise: bool,
    is_large: bool,
}

impl Arc {
    fn add_to(&self, path: &mut Path) {
        const MOST_STEP: f32 = std::f32::consts::FRAC_PI_2;
        let Some(from) = path.current() else {
            return;
        };
        let (sin, cos) = self.turn.sin_cos();
        let into =
            |point: Point| Point::new(cos * point.x + sin * point.y, cos * point.y - sin * point.x);
        let out =
            |point: Point| Point::new(cos * point.x - sin * point.y, sin * point.x + cos * point.y);
        let half = into(Point::new(
            (from.x - self.to.x) / 2.0,
            (from.y - self.to.y) / 2.0,
        ));
        let (mut across, mut down) = (self.radii.x.abs(), self.radii.y.abs());
        if across == 0.0 || down == 0.0 {
            path.line_to(self.to);
            return;
        }
        let need = (half.x / across).powi(2) + (half.y / down).powi(2);
        if need > 1.0 {
            (across, down) = (across * need.sqrt(), down * need.sqrt());
        }
        let reach = (across * half.y).powi(2) + (down * half.x).powi(2);
        if reach == 0.0 {
            return;
        }
        let rest = ((across * down).powi(2) - reach).max(0.0) / reach;
        let side = if self.is_large == self.is_clockwise {
            -1.0
        } else {
            1.0
        };
        let shift = side * rest.sqrt();
        let middle = Point::new(
            shift * across * half.y / down,
            -shift * down * half.x / across,
        );
        let turned = out(middle);
        let center = Point::new(
            turned.x + f32::midpoint(from.x, self.to.x),
            turned.y + f32::midpoint(from.y, self.to.y),
        );
        let angle = |x: f32, y: f32| (y / down).atan2(x / across);
        let start = angle(half.x - middle.x, half.y - middle.y);
        let mut sweep = angle(-half.x - middle.x, -half.y - middle.y) - start;
        if self.is_clockwise && sweep < 0.0 {
            sweep += std::f32::consts::TAU;
        } else if !self.is_clockwise && sweep > 0.0 {
            sweep -= std::f32::consts::TAU;
        }
        let steps = (sweep.abs() / MOST_STEP).ceil().max(1.0) as u32;
        let step = sweep / steps as f32;
        let reach = 4.0 / 3.0 * (step / 4.0).tan();
        let place = |x: f32, y: f32| {
            let point = out(Point::new(x * across, y * down));
            Point::new(point.x + center.x, point.y + center.y)
        };
        for index in 0..steps {
            let (first_sin, first_cos) = (start + step * index as f32).sin_cos();
            let (last_sin, last_cos) = (start + step * (index + 1) as f32).sin_cos();
            path.cubic_to(
                place(first_cos - reach * first_sin, first_sin + reach * first_cos),
                place(last_cos + reach * last_sin, last_sin - reach * last_cos),
                place(last_cos, last_sin),
            );
        }
    }
}

fn lines(path: &Path) -> Vec<Vec<Point>> {
    const STEPS: u16 = 32;
    let mut contours: Vec<Vec<Point>> = Vec::new();
    let mut points = path.points().iter().copied();
    let mut next = || points.next().unwrap_or_default();
    for verb in path.verbs() {
        if *verb == Verb::Move {
            contours.push(vec![next()]);
            continue;
        }
        let Some(contour) = contours.last_mut() else {
            break;
        };
        let (Some(first), Some(from)) = (contour.first().copied(), contour.last().copied()) else {
            break;
        };
        let mut curve = |at: &dyn Fn(f32) -> Point| {
            contour.extend((1..=STEPS).map(|step| at(f32::from(step) / f32::from(STEPS))));
        };
        match verb {
            Verb::Move => {}
            Verb::Line => contour.push(next()),
            Verb::Close => contour.push(first),
            Verb::Quad => {
                let (control, to) = (next(), next());
                curve(&|share| {
                    let rest = 1.0 - share;
                    from * (rest * rest) + control * (2.0 * rest * share) + to * (share * share)
                });
            }
            Verb::Cubic => {
                let (one, other, to) = (next(), next(), next());
                curve(&|share| {
                    let rest = 1.0 - share;
                    from * rest.powi(3)
                        + one * (3.0 * rest * rest * share)
                        + other * (3.0 * rest * share * share)
                        + to * share.powi(3)
                });
            }
        }
    }
    contours
}

fn trimmed(path: &Path, start: f32, end: f32) -> Path {
    let contours = lines(path);
    let whole: f32 = contours
        .iter()
        .flat_map(|contour| contour.windows(2))
        .map(|line| line[0].distance(line[1]))
        .sum();
    let mut cut = Path::new();
    let (start, end) = (start.min(end), start.max(end));
    let turns = start.floor();
    let (start, end) = (start - turns, (end - turns).min(start - turns + 1.0));
    add_part(&contours, start * whole, end.min(1.0) * whole, &mut cut);
    if end > 1.0 {
        add_part(&contours, 0.0, (end - 1.0) * whole, &mut cut);
    }
    cut
}

fn add_part(contours: &[Vec<Point>], start: f32, end: f32, into: &mut Path) {
    let mut walked = 0.0;
    let mut place = None;
    for contour in contours {
        for line in contour.windows(2) {
            let [from, to] = [line[0], line[1]];
            let len = from.distance(to);
            let (first, last) = ((start - walked).max(0.0), (end - walked).min(len));
            walked += len;
            if len == 0.0 || first >= last {
                continue;
            }
            let at = |way: f32| from + (to - from) * (way / len);
            let begin = at(first);
            if place != Some(begin) {
                into.move_to(begin);
            }
            let finish = if last == len { to } else { at(last) };
            into.line_to(finish);
            place = Some(finish);
        }
        place = None;
    }
}
