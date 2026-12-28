use std::marker::PhantomData;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{Argument, User};

use super::fields::Handles;

pub(in crate::driver) const SLOT_LEN: u64 = 8;

pub(in crate::driver) struct Slot<T> {
    address: u64,
    object: PhantomData<fn() -> T>,
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Slot<T> {}

impl<T> Argument for Slot<T> {
    fn from_raw(address: u64) -> Self {
        Self {
            address,
            object: PhantomData,
        }
    }
}

impl<T: 'static> Slot<T> {
    pub(in crate::driver) fn get(self) -> Option<&'static T> {
        if self.address == 0 {
            return None;
        }
        unsafe { (self.address as *const *const T).read_unaligned().as_ref() }
    }

    pub(in crate::driver) fn address(self) -> u64 {
        self.address
    }

    pub(in crate::driver) fn put(self, object: Option<Box<T>>) -> Result<(), NtStatus> {
        let address = object.map_or(0, |object| Box::into_raw(object) as u64);
        User::new(self.address).write(address)
    }

    pub(in crate::driver) fn take(self) -> Option<Box<T>> {
        if self.address == 0 {
            return None;
        }
        let at = self.address as *mut *mut T;
        unsafe {
            let object = at.read_unaligned();
            at.write_unaligned(std::ptr::null_mut());
            (!object.is_null()).then(|| Box::from_raw(object))
        }
    }

    pub(in crate::driver) fn read_all(
        at: Handles,
        count: usize,
    ) -> impl ExactSizeIterator<Item = Option<&'static T>> {
        (0..count).map(move |index| Self::from_raw(at.get(index)?).get())
    }
}
