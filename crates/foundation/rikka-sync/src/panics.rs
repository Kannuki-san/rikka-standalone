use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs `work` and returns the payload of its panic, if it panics.
///
/// Generic code catches panics through this function because [`catch_unwind`] would be compiled
/// into the caller's crate, whose code generator may not support unwinding.
#[inline(never)]
pub fn catch_panic(work: &mut dyn FnMut()) -> Result<(), Box<dyn Any + Send>> {
    catch_unwind(AssertUnwindSafe(work))
}
