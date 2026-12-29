use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use rikka_android_binder::{Binder, Caller, Error, Result};
use rikka_android_fmq::Queue;
use rikka_android_interfaces::android::hardware::common::NativeHandle;
use rikka_android_interfaces::android::hardware::media::bufferpool2::i_client_manager::Registration;
use rikka_android_interfaces::android::hardware::media::bufferpool2::i_connection::{
    FetchInfo, FetchResult,
};
use rikka_android_interfaces::android::hardware::media::bufferpool2::{
    BufferStatus, BufferStatusMessage, IAccessorProxy, IClientManager, IConnectionProxy, IObserver,
    IObserverServer,
};
use rikka_sync::Mutex;

use crate::failure::corrupted;

const VERSION: i32 = 2;
const NOBODY: i64 = -1;
const UNUSED_FOR: Duration = Duration::from_secs(30);

struct Sender {
    connection: IConnectionProxy,
    messages: Queue,
}

struct Pool {
    accessor: Binder,
    used: Mutex<Instant>,
    sender: Mutex<Sender>,
}

#[derive(Default)]
pub(crate) struct Pools(Mutex<HashMap<i64, Arc<Pool>>>);

impl std::fmt::Debug for Pools {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Pools").finish_non_exhaustive()
    }
}

struct Deaf;

impl IObserver for Deaf {
    const INTERFACE_VERSION: i32 = VERSION;

    fn on_message(&self, _: Caller, _: i64, _: i32) -> Result<()> {
        Ok(())
    }
}

impl Pool {
    fn connect(accessor: Binder) -> Result<(i64, Self)> {
        let observer = Binder::new(IObserverServer(Deaf));
        let known = IAccessorProxy(accessor.clone())
            .connect(&Some(observer))?
            .ok_or(Error::Parcel)?;
        let connection = known.connection.ok_or(Error::Parcel)?;
        let messages = known.to_fmq_desc.ok_or(Error::Parcel)?;
        let sender = Sender {
            connection: IConnectionProxy(connection),
            messages: Queue::open(messages)?,
        };
        let pool = Self {
            accessor,
            used: Mutex::new(Instant::now()),
            sender: Mutex::new(sender),
        };
        Ok((known.connection_id, pool))
    }

    fn touch(&self) {
        *self.used.lock() = Instant::now();
    }
}

impl Sender {
    fn tell(&mut self, lent: &BufferStatusMessage, status: BufferStatus) -> Result<()> {
        let mut message = Vec::with_capacity(40);
        message.extend(lent.transaction_id.to_le_bytes());
        message.extend(lent.buffer_id.to_le_bytes());
        message.extend(status.0.to_le_bytes());
        message.extend(lent.connection_id.to_le_bytes());
        message.extend(NOBODY.to_le_bytes());
        message.extend(0_i64.to_le_bytes());
        if !self.messages.write(&message) {
            self.connection.sync()?;
            if !self.messages.write(&message) {
                return Err(corrupted("pool of buffers does not listen"));
            }
        }
        Ok(())
    }

    fn fetch(&self, lent: &BufferStatusMessage) -> Result<NativeHandle> {
        let wanted = FetchInfo {
            transaction_id: lent.transaction_id,
            buffer_id: lent.buffer_id,
        };
        let fetched = self.connection.fetch(&vec![wanted])?;
        match fetched.into_iter().next() {
            Some(FetchResult::Buffer(Some(buffer))) => buffer
                .buffer
                .ok_or_else(|| corrupted("buffer has no memory")),
            _ => Err(corrupted("buffer is not in its pool")),
        }
    }
}

impl Pools {
    fn register(&self, accessor: Binder) -> Result<Registration> {
        self.0
            .lock()
            .retain(|_, pool| pool.used.lock().elapsed() < UNUSED_FOR);
        if let Some(connection_id) = self.known(&accessor) {
            return Ok(Registration {
                connection_id,
                is_new: false,
            });
        }
        let (connection_id, pool) = Pool::connect(accessor)?;
        self.0.lock().insert(connection_id, Arc::new(pool));
        Ok(Registration {
            connection_id,
            is_new: true,
        })
    }

    fn known(&self, accessor: &Binder) -> Option<i64> {
        let known = self.0.lock();
        let mut known = known.iter();
        let (number, pool) = known.find(|(_, pool)| pool.accessor == *accessor)?;
        pool.touch();
        Some(*number)
    }

    pub(crate) fn with_lent<T>(
        &self,
        lent: &BufferStatusMessage,
        read: impl FnOnce(&NativeHandle) -> Result<T>,
    ) -> Result<T> {
        let pool = self.0.lock().get(&lent.connection_id).cloned();
        let pool = pool.ok_or_else(|| corrupted("nobody lends this buffer"))?;
        pool.touch();
        let mut sender = pool.sender.lock();
        sender.tell(lent, BufferStatus::TRANSFER_FROM)?;
        let fetched = sender.fetch(lent);
        let status = match &fetched {
            Ok(_) => BufferStatus::TRANSFER_OK,
            Err(_) => BufferStatus::TRANSFER_ERROR,
        };
        sender.tell(lent, status)?;
        let done = read(&fetched?);
        sender.tell(lent, BufferStatus::NOT_USED)?;
        done
    }
}

pub(crate) struct Manager(pub(crate) Weak<Pools>);

impl Manager {
    fn register(&self, accessor: Option<Binder>) -> Result<Option<Registration>> {
        let pools = self.0.upgrade().ok_or(Error::Dead)?;
        pools.register(accessor.ok_or(Error::Parcel)?).map(Some)
    }
}

impl IClientManager for Manager {
    const INTERFACE_VERSION: i32 = VERSION;

    fn register_sender(&self, _: Caller, pool: Option<Binder>) -> Result<Option<Registration>> {
        self.register(pool)
    }

    fn register_passive_sender(
        &self,
        _: Caller,
        pool: Option<Binder>,
    ) -> Result<Option<Registration>> {
        self.register(pool)
    }
}
