use std::collections::VecDeque;
use std::sync::{Arc, Weak};

use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_shared::Mutex;

use super::factory::WorkerFactory;
use super::sync::{Deadline, Semaphore, SyncDevice, Waitable};
use crate::thread::current_thread_id;

const PACKET_LIMIT: u32 = i32::MAX as u32;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct Packet {
    pub(crate) key: u64,
    pub(crate) context: u64,
    pub(crate) status: u64,
    pub(crate) information: u64,
}

unsafe impl Plain for Packet {}

#[derive(Debug)]
struct Posted {
    packet: Packet,
    ticket: Option<u64>,
}

#[derive(Debug)]
pub(crate) struct IoCompletion {
    packets: Mutex<VecDeque<Posted>>,
    available: Semaphore,
    factory: Mutex<Weak<WorkerFactory>>,
}

impl Default for IoCompletion {
    fn default() -> Self {
        Self {
            packets: Mutex::default(),
            available: Semaphore::new(0, PACKET_LIMIT),
            factory: Mutex::default(),
        }
    }
}

impl IoCompletion {
    pub(crate) fn serve(&self, factory: &Arc<WorkerFactory>) {
        *self.factory.lock() = Arc::downgrade(factory);
    }

    pub(crate) fn post(&self, packet: Packet) -> Result<(), NtStatus> {
        self.enqueue(Posted {
            packet,
            ticket: None,
        })
    }

    pub(crate) fn post_for_wait(&self, packet: Packet, ticket: u64) -> Result<(), NtStatus> {
        self.enqueue(Posted {
            packet,
            ticket: Some(ticket),
        })
    }

    pub(crate) fn has_ticket(&self, ticket: u64) -> bool {
        let packets = self.packets.lock();
        packets.iter().any(|posted| posted.ticket == Some(ticket))
    }

    pub(crate) fn take_back(&self, device: &SyncDevice, ticket: u64) -> bool {
        let mut packets = self.packets.lock();
        let place = packets
            .iter()
            .position(|posted| posted.ticket == Some(ticket));
        let Some(place) = place else {
            return false;
        };
        packets.remove(place);
        drop(packets);
        let at_once = Deadline::PAST;
        let counted = device.wait(&[self.waitable()], false, at_once, current_thread_id());
        if let Err(status) = counted {
            tracing::warn!(%status, "failed to count packets");
        }
        true
    }

    fn enqueue(&self, posted: Posted) -> Result<(), NtStatus> {
        self.packets.lock().push_back(posted);
        self.available.release(1)?;
        let factory = self.factory.lock().upgrade();
        if let Some(factory) = factory {
            factory.staff()?;
        }
        Ok(())
    }

    pub(crate) fn len(&self) -> usize {
        self.packets.lock().len()
    }

    pub(crate) fn take(
        &self,
        device: &SyncDevice,
        limit: usize,
        deadline: Deadline,
    ) -> Result<Vec<Packet>, NtStatus> {
        let mut taken = Vec::new();
        let mut deadline = deadline;
        while taken.len() < limit {
            let waited = device.wait(&[self.waitable()], false, deadline, current_thread_id())?;
            if waited == NtStatus::TIMEOUT {
                break;
            }
            let next = self.packets.lock().pop_front();
            if let Some(posted) = next {
                taken.push(posted.packet);
                deadline = Deadline::PAST;
            }
        }
        Ok(taken)
    }

    pub(crate) fn put_back(&self) -> Result<(), NtStatus> {
        self.available.release(1).map(drop)
    }

    pub(crate) fn waitable(&self) -> Waitable<'_> {
        self.available.waitable()
    }
}
