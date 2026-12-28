use std::sync::Arc;

use rikka_nt_abi::{Handle, NtStatus};

use super::{Message, Parcel, Port};
use crate::memory::{Placement, Protect};
use crate::objects::{Object, Section};
use crate::process::Process;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mapped {
    pub(crate) base: u64,
    pub(crate) len: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct SharedView {
    section: Arc<Object>,
    offset: u64,
    len: u64,
}

impl SharedView {
    pub(crate) fn new(section: Handle, offset: u64, len: u64) -> Result<Self, NtStatus> {
        let section = Process::current().handles.get(section)?;
        section.expect::<Section>()?;
        Ok(Self {
            section,
            offset,
            len,
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Handshake {
    offered: Option<SharedView>,
    taken: Mapped,
    returned: Mapped,
    unconfirmed: Option<(Arc<Message>, Parcel)>,
    mapped: Vec<u64>,
}

impl Port {
    pub(crate) fn map_view(&self, view: SharedView) -> Result<Mapped, NtStatus> {
        let process = self.process.as_ref().ok_or(NtStatus::INVALID_PARAMETER)?;
        let mapped = process.within(move |process| {
            let range = view.section.expect::<Section>()?.map(
                &process.memory,
                Placement::ANYWHERE,
                view.offset,
                view.len as usize,
                Protect::READ_WRITE,
            )?;
            Ok(Mapped {
                base: range.start as u64,
                len: range.len() as u64,
            })
        })?;
        self.handshake.lock().mapped.push(mapped.base);
        Ok(mapped)
    }

    pub(crate) fn unmap_views(&self) {
        let mapped = std::mem::take(&mut self.handshake.lock().mapped);
        let Some(process) = self.process.as_ref().filter(|_| !mapped.is_empty()) else {
            return;
        };
        let unmapped = process.within(move |process| {
            for base in mapped {
                process.memory.unmap(base as usize, false)?;
            }
            Ok(())
        });
        if let Err(status) = unmapped {
            tracing::debug!(%status, "views of port were gone already");
        }
    }

    pub(crate) fn offer_view(&self, view: SharedView) -> Result<Mapped, NtStatus> {
        let mapped = self.map_view(view.clone())?;
        self.handshake.lock().offered = Some(view);
        Ok(mapped)
    }

    pub(crate) fn take_offered(&self, client: &Self) -> Result<Mapped, NtStatus> {
        let offered = client.handshake.lock().offered.take();
        let taken = offered.map_or(Ok(Mapped::default()), |view| self.map_view(view))?;
        client.handshake.lock().taken = taken;
        Ok(taken)
    }

    pub(crate) fn return_view(
        &self,
        client: &Self,
        view: SharedView,
    ) -> Result<[Mapped; 2], NtStatus> {
        let own = self.map_view(view.clone())?;
        let returned = client.map_view(view)?;
        client.handshake.lock().returned = returned;
        Ok([own, returned])
    }

    pub(crate) fn exchanged_views(&self) -> [Mapped; 2] {
        let handshake = self.handshake.lock();
        [handshake.taken, handshake.returned]
    }

    pub(crate) fn confirm_later(&self, request: Arc<Message>, answer: Parcel) {
        self.handshake.lock().unconfirmed = Some((request, answer));
    }

    pub(crate) fn confirm_now(&self) -> Result<(), NtStatus> {
        let unconfirmed = self.handshake.lock().unconfirmed.take();
        let (request, answer) = unconfirmed.ok_or(NtStatus::INVALID_PORT_HANDLE)?;
        Self::confirm(&request, answer);
        Ok(())
    }

    pub(crate) fn abandon_handshake(&self) {
        let unconfirmed = self.handshake.lock().unconfirmed.take();
        if let Some((request, _)) = unconfirmed {
            Self::refuse(&request);
        }
        self.unmap_views();
    }
}
