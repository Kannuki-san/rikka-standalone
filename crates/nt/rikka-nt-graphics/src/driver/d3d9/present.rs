use rikka_nt_abi::NtStatus;

use super::device::{DeviceState, Owner};
use super::handle::find;
use super::picture::Place;
use super::result;
use super::surface::Surface;
use crate::composition::Shown;
use crate::driver::fields::{Fields, Mailbox, Record, read_table};
use crate::driver::immediate::window::{self, Picture, Presents};

#[derive(Debug)]
pub(super) struct Presenter {
    device: u64,
    present: u64,
    context: u64,
    mailbox: Mailbox,
}

impl Presenter {
    pub(super) fn new(device: u64, callbacks: u64) -> Result<Self, NtStatus> {
        const PRESENT: usize = 5;
        let mailbox = Mailbox::new()?;
        Ok(Self {
            device,
            present: read_table(callbacks, PRESENT)?,
            context: mailbox.create_context(device, callbacks)?,
            mailbox,
        })
    }

    fn call(&self, source: u32) -> Result<u32, NtStatus> {
        const CONTEXTS: usize = 64;
        const REST: usize = 64;
        let mut request = Record::default()
            .word(source)
            .word(0)
            .pointer(self.context)
            .word(0);
        for _ in 0..CONTEXTS {
            request = request.pointer(0);
        }
        self.mailbox
            .send(self.present, self.device, &request.zeros(REST))
    }
}

impl Presents for DeviceState {
    fn show(&self, picture: Picture, shown: Shown) {
        window::show(&self.recorder, &self.lead, picture, shown);
    }
}

pub(super) fn present(owner: Owner, request: u64) -> u32 {
    let read = || -> Result<_, NtStatus> {
        let mut asked = Fields::new(request);
        let (source, part) = (asked.pointer()?, asked.word()?);
        let (target, target_part) = (asked.pointer()?, asked.word()?);
        let [flags, interval] = asked.words()?;
        tracing::debug!(
            source,
            part,
            target,
            target_part,
            flags,
            interval,
            "Direct3D 9 presents"
        );
        Ok((source, part))
    };
    let (Some(state), Ok((source, part))) = (owner.get(), read()) else {
        return result::INVALID_ARGUMENT;
    };
    let shown = find::<Surface>(source).and_then(|surface| Some((surface, surface.resource?)));
    let Some((surface, resource)) = shown else {
        return result::INVALID_ARGUMENT;
    };
    let film = if surface.is_yuv() {
        let space = surface.usual_space();
        let place = Place {
            surface,
            part,
            space,
        };
        { state.side(&place, false).ok() }.map(|(side, _)| (side, space))
    } else {
        None
    };
    let picture = Picture {
        owner: state,
        resource,
        layer: part,
        film,
    };
    window::present(vec![picture], || state.presenter.call(resource.number))
        .unwrap_or(result::FAILED)
}

pub(super) fn set_display_mode(_owner: u64, _request: u64) -> u32 {
    result::OK
}
