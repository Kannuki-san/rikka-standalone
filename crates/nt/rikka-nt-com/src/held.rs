use rikka_nt_abi::Guid;
use rikka_nt_kernel::subsystem::{User, Width};

use crate::{Foreign, HResult, Outcome, Scratch};

const QUERY: usize = 0;

/// An object of the program for as long as this lives. Only a thread of the
/// program may let go of it, without any lock.
#[derive(Debug)]
pub struct Held(Option<Foreign>);

impl Held {
    /// Takes a reference to the object at `address`.
    ///
    /// # Errors
    ///
    /// Fails when there is no object.
    pub fn new(address: u64) -> Outcome<Self> {
        if address == 0 {
            return Err(HResult::POINTER);
        }
        Ok(Self(Some(Foreign::new(address)?)))
    }

    /// Takes over a reference the program gave away.
    ///
    /// # Errors
    ///
    /// Fails when there is no object.
    pub fn adopt(address: u64) -> Outcome<Self> {
        if address == 0 {
            return Err(HResult::POINTER);
        }
        Ok(Self(Some(Foreign::adopt(address))))
    }

    #[must_use]
    pub fn address(&self) -> u64 {
        self.0.as_ref().map_or(0, Foreign::address)
    }

    /// Calls the method at `index` of its interface.
    ///
    /// # Errors
    ///
    /// Fails when the method does.
    pub fn call(&self, index: usize, arguments: &[u64]) -> Outcome {
        let object = self.0.as_ref().ok_or(HResult::POINTER)?;
        match HResult(object.call(index, arguments)?) {
            result if result.is_failure() => Err(result),
            result => Ok(result),
        }
    }

    /// Asks the object for another one, which the method puts where its last
    /// argument points.
    ///
    /// # Errors
    ///
    /// Fails when the method does or there is none.
    pub fn get(&self, index: usize, arguments: &[u64]) -> Outcome<Self> {
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 8])?;
        self.call(index, &[arguments, &[at]].concat())?;
        Self::adopt(Width::of_process().read(at)?)
    }

    /// Another interface of the object.
    ///
    /// # Errors
    ///
    /// Fails when it has no such interface.
    pub fn query(&self, id: &Guid) -> Outcome<Self> {
        let scratch = Scratch::new()?;
        let id = scratch.put(&id.0)?;
        self.get(QUERY, &[id])
    }

    /// Hands the object to the program with a reference of its own.
    ///
    /// # Errors
    ///
    /// Fails when `to` cannot be written.
    pub fn give(&self, to: User<u64>) -> Outcome {
        let another = Foreign::new(self.address())?;
        Width::of_process().write(to.address(), another.address())?;
        Ok(HResult::OK)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(object) = self.0.take() {
            object.release();
        }
    }
}
