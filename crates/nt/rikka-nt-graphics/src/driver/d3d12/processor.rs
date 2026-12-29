use rikka_nt_kernel::subsystem::User;
use rikka_nt_video::{Conversion, Placement, Space, Turn};
use rikka_vulkan::vk;

use super::descriptor::resource_of;
use super::device::Owner;
use super::heap::{Resource, Texture};
use super::list::{ListSlot, record};
use super::view;
use crate::driver::slot::Slot;
use crate::driver::{area_of, result};
use crate::gpu::{EVERYTHING, Error};
use crate::kmt::structures;
use crate::video::{
    Background, Blend, FILTERS, Format, Layer, Processor, Side, image_count, intersection,
    screen_light, tuning,
};

structures! {
    CreateProcessor {
        mask: u32,
        output: OutputDescription,
        inputs: u64,
        input_count: u32,
        padding: u32,
        session: u64,
    }
    OutputDescription {
        format: u32,
        space: u32,
        alpha_mode: u32,
        alpha_stream: u32,
        background: [f32; 4],
        rate: [u32; 2],
        is_stereo: u32,
    }
    InputDescription {
        format: u32,
        space: u32,
        aspects: [u32; 4],
        rate: [u32; 2],
        source_sizes: [u32; 4],
        target_sizes: [u32; 4],
        is_oriented: u32,
        filters: u32,
        stereo: u32,
        deinterlacing: u32,
        is_blended: u32,
        has_key: u32,
        key: [f32; 2],
        past_count: u32,
        future_count: u32,
        is_automatic: u32,
    }
    Input {
        texture: u64,
        part: u32,
        padding: u32,
        references: [u64; 6],
    }
    InputArguments {
        inputs: [Input; 2],
        source: [i32; 4],
        target: [i32; 4],
        orientation: u32,
        flags: u32,
        output_index: u32,
        input_index: u32,
        levels: [i32; 32],
        is_blended: u32,
        opacity: f32,
        fields: u32,
        end: u32,
    }
    OutputArguments {
        texture: u64,
        part: u32,
        padding: u32,
        other_texture: u64,
        other_part: u32,
        more_padding: u32,
        target: [i32; 4],
    }
}

const _: () = assert!(size_of::<CreateProcessor>() == 72);
const _: () = assert!(size_of::<InputDescription>() == 108);
const _: () = assert!(size_of::<InputArguments>() == 320);
const _: () = assert!(size_of::<OutputArguments>() == 48);

pub(super) const MOST_STREAMS: u32 = 16;

#[derive(Debug)]
pub(super) struct ProcessorState {
    output: OutputDescription,
    inputs: Vec<InputDescription>,
}

pub(super) fn create(
    _owner: Owner,
    request: User<CreateProcessor>,
    slot: Slot<ProcessorState>,
) -> u32 {
    let made = || {
        let asked = request.read()?;
        let count = asked.input_count.min(MOST_STREAMS) as usize;
        slot.put(Some(Box::new(ProcessorState {
            output: asked.output,
            inputs: User::new(asked.inputs).read_all(count)?,
        })))
    };
    result::of(made())
}

pub(super) fn destroy(_owner: Owner, slot: Slot<ProcessorState>) {
    slot.take();
}

fn space_of(number: u32, format: Format) -> Space {
    let space = Space::from_number(number).unwrap_or_default();
    space.fitting(format.is_yuv())
}

fn is_empty([left, top, right, bottom]: [i32; 4]) -> bool {
    right <= left || bottom <= top
}

#[derive(Clone, Copy, Debug)]
struct Stream {
    description: InputDescription,
    arguments: InputArguments,
    texture: &'static Texture,
    index: u32,
}

impl Stream {
    fn new(description: InputDescription, arguments: InputArguments, index: usize) -> Option<Self> {
        let is_shown = !is_empty(arguments.source) && !is_empty(arguments.target);
        let texture = resource_of(arguments.inputs[0].texture)?.texture()?;
        is_shown.then_some(Self {
            description,
            arguments,
            texture,
            index: index as u32,
        })
    }

    fn side(&self) -> Result<Side, Error> {
        view::picture_read(self.texture, self.arguments.inputs[0].part)
    }

    fn field(&self) -> Option<u32> {
        const UPPER_FIRST: u32 = 1;
        const LOWER_FIRST: u32 = 2;
        const BOB: u32 = 1;
        let second = self.arguments.output_index & 1;
        match self.arguments.fields {
            UPPER_FIRST if self.description.deinterlacing & BOB != 0 => Some(second),
            LOWER_FIRST if self.description.deinterlacing & BOB != 0 => Some(1 - second),
            _ => None,
        }
    }

    fn layer<'a>(
        &self,
        from: &'a Side,
        output: &OutputDescription,
        to: &Side,
        clip: vk::Rect2D,
    ) -> Layer<'a> {
        const FROM_STREAM: u32 = 3;
        let (description, arguments) = (&self.description, &self.arguments);
        let decides_alpha = output.alpha_mode == FROM_STREAM && output.alpha_stream == self.index;
        let is_blended = description.is_blended != 0 && arguments.is_blended != 0;
        let key = (description.has_key != 0).then_some(description.key);
        let blend = if decides_alpha {
            Blend::ReplaceAll
        } else if is_blended || key.is_some() {
            Blend::Over
        } else {
            Blend::Replace
        };
        let (turn, mirrors) = Turn::from_orientation(arguments.orientation);
        let size = from.size.map(|side| side as f32);
        let source = arguments.source.map(|edge| edge as f32);
        let levels: [Option<i32>; FILTERS] = std::array::from_fn(|filter| {
            (description.filters & 1 << filter != 0).then_some(arguments.levels[filter])
        });
        let from_space = space_of(description.space, from.format);
        let space = space_of(output.space, to.format);
        Layer {
            from,
            conversion: Conversion::new(
                (from_space, from.format.depth),
                (space, to.format.depth),
                &tuning(levels),
                screen_light(),
            ),
            placement: Placement {
                size,
                source: Placement::area_of(size, source, turn, mirrors),
                target: arguments.target.map(|edge| edge as f32),
                turn,
                mirrors,
            },
            clip: intersection(area_of(arguments.target), clip),
            blend,
            opacity: if is_blended { arguments.opacity } else { 1.0 },
            has_alpha: from.format.has_alpha && (is_blended || decides_alpha),
            key,
            field: self.field(),
            is_top_left: [from_space.is_top_left, space.is_top_left],
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Target {
    description: OutputDescription,
    texture: &'static Texture,
    part: u32,
    area: [i32; 4],
}

impl Target {
    fn background(&self) -> Option<Background> {
        const FROM_BACKGROUND: u32 = 1;
        const KEEPS: u32 = 2;
        let mut color = self.description.background;
        if !matches!(self.description.alpha_mode, FROM_BACKGROUND | KEEPS) {
            color[3] = 1.0;
        }
        Some(Background {
            color,
            area: area_of(self.area),
        })
    }
}

pub(super) fn process(
    list: ListSlot,
    processor: Slot<ProcessorState>,
    output: User<OutputArguments>,
    inputs: User<InputArguments>,
    count: u32,
) {
    let (Some(processor), Ok(output)) = (processor.get(), output.read()) else {
        return;
    };
    let Ok(given) = inputs.read_all(count.min(MOST_STREAMS) as usize) else {
        return;
    };
    let Some(texture) = resource_of(output.texture).and_then(Resource::texture) else {
        return;
    };
    let target = Target {
        description: processor.output,
        texture,
        part: output.part,
        area: output.target,
    };
    let streams: Vec<Stream> = { processor.inputs.iter().zip(given).enumerate() }
        .filter_map(|(index, (description, given))| Stream::new(*description, given, index))
        .collect();
    record(list, move |recording| {
        recording.barrier(EVERYTHING);
        let device = recording.device;
        let to = view::picture_drawn(device, target.texture, target.part)?;
        let clip = area_of(target.area);
        let sides = { streams.iter() }
            .map(Stream::side)
            .collect::<Result<Vec<_>, _>>()?;
        let layers: Vec<_> = { streams.iter().zip(&sides) }
            .map(|(stream, side)| stream.layer(side, &target.description, &to, clip))
            .collect();
        let background = target.background();
        let room = recording.pool.heap_room(device, image_count(&layers))?;
        let commands = recording.commands;
        Processor::of(device)?.record(device, commands, &to, background, &layers, &room)?;
        recording.forget_bindings();
        recording.barrier(EVERYTHING);
        Ok(())
    });
}
