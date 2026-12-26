use super::decode::{Semantic, usage};
use super::machine::{Machine, OWN};
use super::{ScreenCoordinates, ScreenVertices, inputs, location_of, placement};
use crate::emit::values::Value;
use crate::spirv::op;

fn color(index: u32) -> u32 {
    location_of(Semantic {
        usage: usage::COLOR,
        index,
    })
}

fn coordinates(index: u32) -> u32 {
    location_of(Semantic {
        usage: usage::COORDINATES,
        index,
    })
}

const FOG: Semantic = Semantic {
    usage: usage::FOG,
    index: 0,
};

pub(super) fn provided(vertices: &ScreenVertices) -> u32 {
    let mut provided = 1 << color(0) | 1 << color(1) | 1 << location_of(FOG);
    for (index, coordinate) in (0..).zip(&vertices.coordinates) {
        if coordinate.count > 0 {
            provided |= 1 << coordinates(index);
        }
    }
    provided
}

pub(super) fn build(machine: &mut Machine, vertices: &ScreenVertices) {
    machine.version = (1, 1);
    let position = machine.attribute(inputs::POSITION);
    machine.place_on_screen(position);
    let [first, second] = [0, 1].map(|index| {
        vertices.has_colors[index].then(|| machine.attribute(inputs::COLORS + index as u32))
    });
    let fog = if vertices.has_fog {
        let fog = machine.attribute(inputs::FOG);
        machine.part(fog, 0)
    } else {
        match second {
            Some(specular) => machine.part(specular, 3),
            None => machine.number(1.0, 1),
        }
    };
    let fog = machine.emit.spread(fog, 4);
    let first = first.unwrap_or_else(|| machine.number(1.0, 4));
    let second = second.unwrap_or_else(|| machine.number(0.0, 4));
    let written = [
        (color(0), first),
        (color(1), second),
        (location_of(FOG), fog),
    ];
    for (location, value) in written {
        let target = machine.output(location);
        machine.set(target, value);
    }
    for (index, coordinate) in (0..).zip(&vertices.coordinates) {
        if coordinate.count > 0 {
            machine.pass_coordinates(index, *coordinate);
        }
    }
    if vertices.has_point_size {
        let size = machine.attribute(inputs::POINT_SIZE);
        let size = machine.part(size, 0);
        let target = machine.point_size_output();
        machine.set(target, size);
    }
}

impl Machine<'_> {
    fn place_on_screen(&mut self, position: Value) {
        let scale = self.row(OWN, placement::SCALE, None);
        let offset = self.row(OWN, placement::OFFSET, None);
        let inverse = self.part(position, 3);
        let zero = self.number(0.0, 1);
        let one = self.number(1.0, 1);
        let is_flat = self.compare(op::F_ORD_EQUAL, inverse, zero);
        let inverse = self.choose(is_flat, one, inverse);
        let w = self.div(one, inverse);
        let scaled = self.mul(position, scale);
        let moved = self.add(scaled, offset);
        let place = self.parts(moved, &[0, 1, 2]);
        let place = self.mul(place, w);
        let place = self.join(&[place, w]);
        let target = self.position_output();
        self.set(target, place);
    }

    fn pass_coordinates(&mut self, index: u32, coordinate: ScreenCoordinates) {
        let mut value = self.attribute(inputs::COORDINATES + index);
        let count = usize::from(coordinate.count);
        if coordinate.is_projected && (2..4).contains(&count) {
            let (front, divisor) = (self.parts(value, &[0, 1, 2]), self.part(value, count - 1));
            value = self.join(&[front, divisor]);
        }
        let target = self.output(coordinates(index));
        self.set(target, value);
    }
}
