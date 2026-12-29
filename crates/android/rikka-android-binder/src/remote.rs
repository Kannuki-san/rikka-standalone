use std::fmt;
use std::sync::Arc;

use crate::connection::Shared;
use crate::driver::TF_ONE_WAY;
use crate::error::Result;
use crate::object::Stability;
use crate::reader::Reader;
use crate::writer::Writer;

pub(crate) struct Reference {
    pub(crate) connection: Arc<Shared>,
    pub(crate) handle: u32,
    pub(crate) stability: Stability,
}

impl Drop for Reference {
    fn drop(&mut self) {
        self.connection.forget(self);
    }
}

/// An object of another process.
#[derive(Clone)]
pub struct Remote(pub(crate) Arc<Reference>);

impl Remote {
    pub(crate) fn handle(&self) -> u32 {
        self.0.handle
    }

    pub(crate) fn stability(&self) -> Stability {
        self.0.stability
    }

    pub(crate) fn connection(&self) -> Arc<Shared> {
        Arc::clone(&self.0.connection)
    }

    pub(crate) fn call(&self, code: u32, data: Writer) -> Result<Reader> {
        let answer = Shared::transact(&self.0.connection, self.0.handle, code, data, 0)?;
        Ok(answer.unwrap_or_else(|| Reader::own(None, Writer::new())))
    }

    pub(crate) fn notify(&self, code: u32, data: Writer) -> Result<()> {
        Shared::transact(&self.0.connection, self.0.handle, code, data, TF_ONE_WAY).map(|_| ())
    }

    /// Runs `react` on a thread of the connection once the object's process is
    /// gone. It never runs if all references to the object go first.
    pub fn when_dead(&self, react: impl FnOnce() + Send + 'static) -> Result<()> {
        self.0.connection.watch(self.0.handle, Box::new(react))
    }
}

impl PartialEq for Remote {
    fn eq(&self, other: &Self) -> bool {
        self.0.handle == other.0.handle && Arc::ptr_eq(&self.0.connection, &other.0.connection)
    }
}

impl Eq for Remote {}

impl fmt::Debug for Remote {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Remote")
            .field(&self.0.handle)
            .finish()
    }
}
