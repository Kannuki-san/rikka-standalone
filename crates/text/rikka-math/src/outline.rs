use std::fmt::Write;

use rikka_text_font::OutlineSink;

pub(crate) struct PathData {
    data: String,
    x: f32,
    y: f32,
    scale: f32,
}

impl PathData {
    pub(crate) fn new(x: f32, y: f32, scale: f32) -> PathData {
        PathData {
            data: String::new(),
            x,
            y,
            scale,
        }
    }

    pub(crate) fn finish(self) -> String {
        self.data
    }

    fn command<const N: usize>(&mut self, letter: char, points: [(f32, f32); N]) {
        self.data.push(letter);
        for (x, y) in points {
            let (x, y) = (self.x + x * self.scale, self.y - y * self.scale);
            let _ = write!(self.data, "{x:.3} {y:.3} ");
        }
    }
}

impl OutlineSink for PathData {
    fn move_to(&mut self, x: f32, y: f32) {
        self.command('M', [(x, y)]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.command('L', [(x, y)]);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.command('Q', [(x1, y1), (x, y)]);
    }

    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.command('C', [(x1, y1), (x2, y2), (x, y)]);
    }

    fn close(&mut self) {
        self.data.push('Z');
    }
}
