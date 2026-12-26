use rikka_nt_kernel::subsystem::call_function;

use super::Failure;
use crate::driver::fields::read_table;

#[derive(Clone, Copy, Debug)]
pub(super) struct Object(u64);

impl Object {
    pub(super) fn new(address: u64) -> Result<Self, Failure> {
        if address == 0 {
            return Err(Failure::Invalid);
        }
        Ok(Self(address))
    }

    pub(super) fn call(self, method: usize, arguments: &[u64]) -> Result<u32, Failure> {
        let mut all = vec![self.0];
        all.extend(arguments);
        let method = read_table(read_table(self.0, 0)?, method)?;
        Ok(call_function(method, &all)? as u32)
    }

    pub(super) fn try_call(self, method: usize, arguments: &[u64]) -> Result<(), Failure> {
        let answer = self.call(method, arguments)?;
        if answer.cast_signed() < 0 {
            tracing::debug!(answer = format_args!("{answer:#x}"), method, "call failed");
            return Err(Failure::Failed);
        }
        Ok(())
    }
}
