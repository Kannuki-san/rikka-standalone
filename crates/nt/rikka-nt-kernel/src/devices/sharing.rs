use std::sync::Arc;

use rikka_nt_abi::NtStatus;

use super::{Control, Device};
use crate::io::{Progress, Request};

const NAMES: [&str; 6] = [
    "lanmandatagramreceiver",
    "lanmanredirector",
    "lanmanserver",
    "srv2",
    "srvadmin",
    "srvnet",
];

pub(super) fn is_known(name: &str) -> bool {
    NAMES.contains(&name)
}

#[derive(Debug)]
struct Sharing(String);

pub(super) fn open(name: &str) -> Arc<dyn Device> {
    Arc::new(Sharing(name.to_owned()))
}

impl Device for Sharing {
    fn kind(&self) -> u32 {
        const NETWORK_FILE_SYSTEM: u32 = 0x14;
        NETWORK_FILE_SYSTEM
    }

    fn control(&self, call: Control, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        tracing::debug!(
            device = self.0,
            code = format_args!("{:#x}", call.code),
            len = call.input.len(),
            capacity = call.capacity,
            "call of file sharing"
        );
        Ok(Progress::done(Vec::new()))
    }
}
