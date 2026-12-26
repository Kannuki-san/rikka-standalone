use crate::arena::Arena;
use crate::kind::{Access, Choice, Command, Count, Kind, Target};
use crate::layout::{Placed, Tables, Width};
use crate::structures::CHOICES;

const NARROW: usize = Width::Narrow.word();
const WIDE: usize = Width::Wide.word();
const MOST_PARAMETERS: usize = 32;

/// The handles calls are dispatched by, which are addresses of the driver for
/// it and something shorter for programs of 32 bits.
pub trait Objects {
    /// The handle of the driver behind one of the program.
    fn wide(&self, narrow: u32) -> u64;

    /// The handle a program has for one of the driver.
    fn narrow(&self, wide: u64) -> u32;
}

unsafe fn read<T: Copy>(at: usize) -> T {
    unsafe { (at as *const T).read_unaligned() }
}

unsafe fn write<T: Copy>(at: usize, value: T) {
    unsafe { (at as *mut T).write_unaligned(value) };
}

unsafe fn copy(from: usize, to: usize, len: usize) {
    unsafe { std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, len) };
}

unsafe fn read_address(at: usize) -> usize {
    unsafe { read::<u32>(at) as usize }
}

#[derive(Clone, Copy, Debug)]
enum Given {
    All,
    At(usize),
}

#[derive(Clone, Copy, Debug)]
struct Answer {
    target: Target,
    narrow: usize,
    wide: usize,
    room: usize,
    given: Given,
}

#[derive(Clone, Copy)]
struct Around {
    placed: &'static Placed,
    narrow: usize,
    wide: usize,
}

impl Around {
    unsafe fn count(self, count: Count) -> (usize, Given) {
        match count {
            Count::Member(member) => {
                let room =
                    unsafe { read_address(self.narrow + self.placed.narrow.offsets[member]) };
                let given = self.wide + self.placed.wide.offsets[member];
                (room, Given::At(given))
            }
            Count::One | Count::Behind(_) | Count::Through(..) => (1, Given::All),
        }
    }
}

struct Conversion<'a, O> {
    tables: &'static Tables,
    objects: &'a O,
    arena: Arena,
    answers: Vec<Answer>,
}

impl<O: Objects> Conversion<'_, O> {
    fn lens(&self, target: Target) -> (usize, usize) {
        match target {
            Target::Words | Target::Objects | Target::Addresses(_) => (NARROW, WIDE),
            Target::Structures(index) => {
                let placed = &self.tables.structures[index];
                (placed.narrow.len, placed.wide.len)
            }
        }
    }

    unsafe fn widen_all(
        &mut self,
        target: Target,
        from: usize,
        (room, given): (usize, Given),
        access: Access,
    ) -> usize {
        if from == 0 {
            return 0;
        }
        let (narrow, wide) = self.lens(target);
        let to = self.arena.allocate(room.max(1) * wide);
        for index in 0..room {
            let (from, to) = (from + index * narrow, to + index * wide);
            unsafe {
                match target {
                    Target::Words => write(to, read_address(from)),
                    Target::Objects if access == Access::Write => {}
                    Target::Objects => write(to, self.objects.wide(read(from))),
                    Target::Structures(index) => self.widen(index, from, to, access),
                    Target::Addresses(index) => {
                        let target = Target::Structures(index);
                        let one = (1, Given::All);
                        write(to, self.widen_all(target, read_address(from), one, access));
                    }
                }
            }
        }
        if access == Access::Write {
            self.answers.push(Answer {
                target,
                narrow: from,
                wide: to,
                room,
                given,
            });
        }
        to
    }

    unsafe fn widen_chain(&mut self, from: usize, access: Access) -> usize {
        let mut from = from;
        while from != 0 {
            let sort = unsafe { read(from) };
            if let Some(index) = self.tables.of_sort(sort) {
                let target = Target::Structures(index);
                return unsafe { self.widen_all(target, from, (1, Given::All), access) };
            }
            tracing::warn!(sort, "unknown structure in a chain of Vulkan");
            from = unsafe { read_address(from + NARROW) };
        }
        0
    }

    unsafe fn widen(&mut self, index: usize, narrow: usize, wide: usize, access: Access) {
        let placed = &self.tables.structures[index];
        let around = Around {
            placed,
            narrow,
            wide,
        };
        for (member, kind) in placed.structure.members.iter().enumerate() {
            let from = narrow + placed.narrow.offsets[member];
            let to = wide + placed.wide.offsets[member];
            unsafe { self.widen_member(*kind, around, from, to, access) };
        }
    }

    unsafe fn widen_member(
        &mut self,
        kind: Kind,
        around: Around,
        from: usize,
        to: usize,
        access: Access,
    ) {
        unsafe {
            match kind {
                Kind::Plain(len, _) => copy(from, to, len as usize),
                Kind::Word => write(to, read_address(from)),
                Kind::Objects(_) if access == Access::Write => {}
                Kind::Objects(count) => {
                    for index in 0..count as usize {
                        let object = self.objects.wide(read(from + index * NARROW));
                        write(to + index * WIDE, object);
                    }
                }
                Kind::Inline(index) => self.widen(index, from, to, access),
                Kind::Choice(index, selector) => {
                    let selected = read(around.narrow + around.placed.narrow.offsets[selector]);
                    match chosen(index, selected) {
                        Some(kind) => self.widen_member(kind, around, from, to, access),
                        None => copy(from, to, self.shared_len(index)),
                    }
                }
                Kind::Next => write(to, self.widen_chain(read_address(from), access)),
                Kind::Ignored => {}
                Kind::To(target, count, access) => {
                    let count = around.count(count);
                    write(
                        to,
                        self.widen_all(target, read_address(from), count, access),
                    );
                }
            }
        }
    }

    fn shared_len(&self, index: usize) -> usize {
        let [narrow, wide] = self.tables.choices[index];
        narrow.min(wide)
    }

    unsafe fn answer(&self, answer: Answer) {
        let count = match answer.given {
            Given::All => answer.room,
            Given::At(at) => unsafe { read_address(at) },
        };
        let (narrow, wide) = self.lens(answer.target);
        for index in 0..count.min(answer.room) {
            let (from, to) = (answer.wide + index * wide, answer.narrow + index * narrow);
            unsafe {
                match answer.target {
                    Target::Words => write(to, read::<u64>(from) as u32),
                    Target::Objects => write(to, self.objects.narrow(read(from))),
                    Target::Structures(index) => self.narrow(index, from, to),
                    Target::Addresses(_) => {}
                }
            }
        }
    }

    unsafe fn narrow(&self, index: usize, wide: usize, narrow: usize) {
        let placed = &self.tables.structures[index];
        for (member, kind) in placed.structure.members.iter().enumerate() {
            let from = wide + placed.wide.offsets[member];
            let to = narrow + placed.narrow.offsets[member];
            let kind = match *kind {
                Kind::Choice(index, selector) => {
                    let selected = unsafe { read(wide + placed.wide.offsets[selector]) };
                    let unknown = Kind::Plain(self.shared_len(index) as u32, 1);
                    chosen(index, selected).unwrap_or(unknown)
                }
                kind => kind,
            };
            unsafe { self.narrow_member(kind, from, to) };
        }
    }

    unsafe fn narrow_member(&self, kind: Kind, from: usize, to: usize) {
        unsafe {
            match kind {
                Kind::Plain(len, _) => copy(from, to, len as usize),
                Kind::Word => write(to, read::<u64>(from) as u32),
                Kind::Objects(count) => {
                    for index in 0..count as usize {
                        let object = self.objects.narrow(read(from + index * WIDE));
                        write(to + index * NARROW, object);
                    }
                }
                Kind::Inline(index) => self.narrow(index, from, to),
                Kind::Choice(..) | Kind::Next | Kind::Ignored | Kind::To(..) => {}
            }
        }
    }

    unsafe fn count(&self, count: Count, command: &Command, arguments: &[u64]) -> (usize, Given) {
        match count {
            Count::One => (1, Given::All),
            Count::Member(index) => (arguments[index] as usize, Given::All),
            Count::Behind(index) => match arguments[index] as usize {
                0 => (0, Given::All),
                at => (unsafe { read_address(at) }, Given::At(at)),
            },
            Count::Through(index, member) => {
                let Kind::To(Target::Structures(structure), ..) = command.parameters[index] else {
                    return (0, Given::All);
                };
                let offset = self.tables.structures[structure].narrow.offsets[member];
                let at = arguments[index] as usize + offset;
                (unsafe { read_address(at) }, Given::At(at))
            }
        }
    }
}

fn chosen(index: usize, selected: i32) -> Option<Kind> {
    let Choice { name, kinds } = &CHOICES[index];
    let found = kinds.iter().find(|(values, _)| values.contains(&selected));
    if found.is_none() {
        tracing::debug!(name, selected, "union of Vulkan is something unknown");
    }
    found.map(|(_, kind)| *kind)
}

impl Command {
    /// Calls `function`, which takes what a driver of 64 bits does, for a
    /// program of 32 bits with its arguments.
    ///
    /// # Safety
    ///
    /// The arguments have to be right for the command, and `function` has to be
    /// that command.
    pub unsafe fn call(
        &self,
        arguments: &[u64],
        objects: &impl Objects,
        function: impl FnOnce(&[u64]) -> u64,
    ) -> u64 {
        let mut conversion = Conversion {
            tables: Tables::get(),
            objects,
            arena: Arena::take(),
            answers: Vec::new(),
        };
        let mut wide = [0; MOST_PARAMETERS];
        for (index, kind) in self.parameters.iter().enumerate() {
            let argument = arguments[index];
            wide[index] = match *kind {
                Kind::Ignored => 0,
                Kind::Objects(_) => objects.wide(argument as u32),
                Kind::To(target, count, access) => unsafe {
                    let count = conversion.count(count, self, arguments);
                    conversion.widen_all(target, argument as usize, count, access) as u64
                },
                Kind::Plain(..) | Kind::Word | Kind::Next | Kind::Inline(_) | Kind::Choice(..) => {
                    argument
                }
            };
        }
        let answer = function(&wide[..self.parameters.len()]);
        for index in (0..conversion.answers.len()).rev() {
            unsafe { conversion.answer(conversion.answers[index]) };
        }
        conversion.arena.put_back();
        answer
    }
}
