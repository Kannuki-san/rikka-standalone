use crate::driver::result::{FAILED, OK};
use ash::vk;
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::Argument as _;

use super::calls::{DeviceState, Owner};
use crate::composition::{Shown, Update};
use crate::driver::fields::{Address, Handles, Mailbox, Record, Request, read_table, requests};
use crate::driver::immediate::copy::Area;
use crate::driver::immediate::resource::Resource;
use crate::driver::immediate::stretch::{Side, Stretch};
use crate::driver::immediate::window::{self, Picture, Presents};
use crate::driver::slot::Slot;

requests! {
    PresentSeveral {
        device: Address,
        surfaces: Address,
        surface_count: u32,
        target: Address,
        target_subresource: u32,
        runtime: Address,
    }
    PresentOne {
        device: Address,
        surface: Address,
        subresource: u32,
        target: Address,
        target_subresource: u32,
        runtime: Address,
    }
    Copy {
        device: Address,
        target: Address,
        target_subresource: u32,
        target_area: [u32; 4],
        source: Address,
        source_subresource: u32,
        flags: u32,
        rotation: u32,
    }
    CopyArea {
        device: Address,
        target: Address,
        target_subresource: u32,
        target_area: [u32; 4],
        source: Address,
        source_subresource: u32,
        source_area: [u32; 4],
        flags: u32,
        rotation: u32,
    }
}

#[derive(Debug)]
pub(super) struct Presenter {
    device: u64,
    present: u64,
    context: u64,
    mailbox: Mailbox,
}

impl Presenter {
    pub(super) fn new(device: u64, kernel: u64, callbacks: u64) -> Result<Self, NtStatus> {
        let mailbox = Mailbox::new()?;
        Ok(Self {
            device,
            present: read_table(callbacks, 0)?,
            context: mailbox.create_context(device, kernel)?,
            mailbox,
        })
    }

    fn call(&self, source: u32, runtime: u64) -> u32 {
        const CONTEXTS: usize = 64;
        const REST: usize = 64;
        let mut request = Record::default()
            .word(source)
            .word(0)
            .pointer(runtime)
            .pointer(self.context)
            .word(0);
        for _ in 0..CONTEXTS {
            request = request.pointer(0);
        }
        self.mailbox
            .send(self.present, self.device, &request.zeros(REST))
            .unwrap_or(FAILED)
    }
}

fn hand_over(device: u64, surfaces: &[u64], runtime: u64) -> u32 {
    let Some(state) = Owner::from_raw(device).get() else {
        return FAILED;
    };
    state.settle();
    let resources = surfaces
        .iter()
        .map(|surface| Slot::<Resource>::from_raw(*surface).get());
    let resources: Vec<&'static Resource> = resources.flatten().collect();
    let Some(resource) = resources.first().copied() else {
        return FAILED;
    };
    let pictures = resources
        .into_iter()
        .map(|resource| Picture {
            owner: state,
            resource,
            layer: 0,
            film: None,
        })
        .collect();
    let answer = window::present(pictures, || state.presenter.call(resource.number, runtime));
    state.have_tidied();
    answer
}

impl Presents for DeviceState {
    fn show(&self, picture: Picture, shown: Shown) {
        window::show(&self.recorder, &self.lead, picture, shown);
        self.tell_failure();
    }

    fn update(&self, picture: Picture, updates: Vec<Update>) {
        window::update(&self.recorder, picture, updates);
        self.tell_failure();
    }
}

pub(super) fn present(request: Request<PresentOne>) -> u32 {
    match request.read() {
        Ok(asked) => hand_over(asked.device.0, &[asked.surface.0], asked.runtime.0),
        Err(_) => FAILED,
    }
}

pub(super) fn present_several(request: Request<PresentSeveral>) -> u32 {
    let Ok(asked) = request.read() else {
        return FAILED;
    };
    const WORDS_EACH: usize = 2;
    let words = Handles::new(asked.surfaces.0);
    let surfaces: Vec<u64> = (0..asked.surface_count as usize)
        .map_while(|index| words.get(index * WORDS_EACH))
        .collect();
    hand_over(asked.device.0, &surfaces, asked.runtime.0)
}

fn side(resource: u64, part: u32, sides: Option<[u32; 4]>) -> Option<Side> {
    let resource = Slot::<Resource>::from_raw(resource).get()?;
    let texture = resource.texture()?;
    let whole = Area::whole(texture.level_extent(texture.place(part).0));
    let area = sides.map_or(whole, |[left, top, right, bottom]| Area {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
        ..whole
    });
    Some(Side {
        resource,
        part,
        area,
    })
}

fn stretch(device: u64, to: Option<Side>, from: Option<Side>) -> u32 {
    let (Some(state), Some(to), Some(from)) = (Owner::from_raw(device).get(), to, from) else {
        return FAILED;
    };
    let is_same = to.area.extent() == from.area.extent();
    let how = Stretch {
        filter: if is_same {
            vk::Filter::NEAREST
        } else {
            vk::Filter::LINEAR
        },
        mirrors: [false; 2],
    };
    state.settle();
    state
        .recorder
        .post(move |context| context.stretch(to, from, how));
    OK
}

pub(super) fn copy(request: Request<Copy>) -> u32 {
    let Ok(asked) = request.read() else {
        return FAILED;
    };
    stretch(
        asked.device.0,
        side(
            asked.target.0,
            asked.target_subresource,
            Some(asked.target_area),
        ),
        side(asked.source.0, asked.source_subresource, None),
    )
}

pub(super) fn copy_area(request: Request<CopyArea>) -> u32 {
    let Ok(asked) = request.read() else {
        return FAILED;
    };
    stretch(
        asked.device.0,
        side(
            asked.target.0,
            asked.target_subresource,
            Some(asked.target_area),
        ),
        side(
            asked.source.0,
            asked.source_subresource,
            Some(asked.source_area),
        ),
    )
}

pub(super) fn accept(_request: u64) -> u32 {
    OK
}
