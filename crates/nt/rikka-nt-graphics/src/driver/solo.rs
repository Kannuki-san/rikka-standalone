use std::cell::UnsafeCell;

#[derive(Default)]
pub(in crate::driver) struct Solo<T>(UnsafeCell<T>);

unsafe impl<T: Send> Sync for Solo<T> {}

impl<T> Solo<T> {
    #[inline(always)]
    pub(in crate::driver) fn with<R>(&self, serve: impl FnOnce(&mut T) -> R) -> R {
        serve(unsafe { &mut *self.0.get() })
    }

    pub(in crate::driver) fn seen<R>(&self, serve: impl FnOnce(&T) -> R) -> R {
        serve(unsafe { &*self.0.get() })
    }
}

impl<T> std::fmt::Debug for Solo<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Solo").finish_non_exhaustive()
    }
}
