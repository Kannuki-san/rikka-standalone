mod message;
mod server;

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_nt_kernel::subsystem::{ObjectRef, process_id, run_beside_person};
use rikka_nt_shared::Mutex;

pub(super) use self::message::{Ending, Message, Rest, TrackerPhase};

#[derive(Debug)]
enum Order {
    Admit {
        connection: u64,
        process: u32,
    },
    Send {
        connection: u64,
        callback: u32,
        message: Message,
    },
}

#[derive(Debug, Default)]
struct Office {
    orders: Mutex<VecDeque<Order>>,
    arrived: OnceLock<ObjectRef>,
    is_open: AtomicBool,
}

static OFFICE: OnceLock<Box<Office>> = OnceLock::new();

pub(super) fn prepare() {
    OFFICE.get_or_init(Box::default);
}

impl Office {
    fn leave(&self, order: Order) {
        self.orders.lock().push_back(order);
        if let Some(Err(status)) = self.arrived.get().map(ObjectRef::set_event) {
            tracing::error!(%status, "failed to tell of a message about visuals");
        }
    }

    fn next(&self) -> Option<Order> {
        self.orders.lock().pop_front()
    }
}

pub(super) fn admit(connection: u64) {
    let Some(office) = OFFICE.get() else {
        return;
    };
    office.leave(Order::Admit {
        connection,
        process: process_id(),
    });
    if office.is_open.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Err(status) = run_beside_person(server::serve) {
        office.is_open.store(false, Ordering::Release);
        tracing::error!(%status, "failed to start sending messages about visuals");
    }
}

pub(super) fn send(connection: u64, callback: u32, message: Message) {
    if let Some(office) = OFFICE.get() {
        office.leave(Order::Send {
            connection,
            callback,
            message,
        });
    }
}
