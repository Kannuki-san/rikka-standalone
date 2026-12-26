use rikka_nt_abi::NtStatus;

use crate::cpu::User;
use crate::user_calls::{Library, UserCalls};

const RUNTIME: &str = "rpcrt4.dll";
const LITTLE_ENDIAN: u32 = 0x10;

#[derive(Clone, Copy, Debug)]
pub(super) struct Syntax {
    pub(super) id: [u8; 16],
    pub(super) version: u16,
}

impl Syntax {
    const TRANSFER: Self = Self {
        id: [
            0x04, 0x5d, 0x88, 0x8a, 0xeb, 0x1c, 0xc9, 0x11, 0x9f, 0xe8, 0x08, 0x00, 0x2b, 0x10,
            0x48, 0x60,
        ],
        version: 2,
    };

    fn bytes(self) -> impl Iterator<Item = u8> {
        self.id
            .into_iter()
            .chain(u32::from(self.version).to_le_bytes())
    }
}

mod message {
    pub(super) const LEN: usize = 0x50;
    pub(super) const BINDING: usize = 0x00;
    pub(super) const REPRESENTATION: usize = 0x08;
    pub(super) const BUFFER: usize = 0x10;
    pub(super) const BUFFER_LEN: usize = 0x18;
    pub(super) const PROCEDURE: usize = 0x1c;
    pub(super) const TRANSFER: usize = 0x20;
    pub(super) const INTERFACE: usize = 0x28;
}

#[derive(Debug)]
pub(super) struct Remote<'a> {
    calls: &'a UserCalls,
    runtime: Library,
    binding: u64,
    interface: u64,
}

impl<'a> Remote<'a> {
    pub(super) fn find(
        calls: &'a UserCalls,
        interface: Syntax,
        object: &str,
    ) -> Result<Self, NtStatus> {
        const INTERFACE_LEN: u32 = 0x60;
        let runtime = calls.load(RUNTIME)?;
        let mut description: Vec<u8> = INTERFACE_LEN.to_le_bytes().to_vec();
        description.extend(interface.bytes());
        description.extend(Syntax::TRANSFER.bytes());
        description.resize(INTERFACE_LEN as usize, 0);
        let (text, binding) = (calls.space(8)?, calls.space(8)?);
        let arguments = [calls.text(object)?, calls.text("ncalrpc")?, 0, 0, 0, text];
        try_call(calls, runtime, "RpcStringBindingComposeW", &arguments)?;
        let arguments = [User::new(text).read()?, binding];
        try_call(calls, runtime, "RpcBindingFromStringBindingW", &arguments)?;
        try_call(calls, runtime, "RpcStringFreeW", &[text])?;
        let remote = Self {
            calls,
            runtime,
            binding: User::new(binding).read()?,
            interface: calls.bytes(&description)?,
        };
        let arguments = [remote.binding, remote.interface];
        try_call(calls, runtime, "RpcEpResolveBinding", &arguments)?;
        Ok(remote)
    }

    pub(super) fn call(&self, procedure: u32, arguments: &[u8]) -> Result<Vec<u8>, NtStatus> {
        const IS_NUMBER: u32 = 0x8000;
        const TRANSFER_AT: u64 = 0x18;
        let at = self.calls.space(message::LEN)?;
        let field = |offset: usize| User::<u8>::new(at).byte_offset(offset);
        let (word, half) = (
            |offset: usize| field(offset).cast::<u64>(),
            |offset: usize| field(offset).cast::<u32>(),
        );
        word(message::BINDING).write(self.binding)?;
        half(message::REPRESENTATION).write(LITTLE_ENDIAN)?;
        half(message::BUFFER_LEN).write(arguments.len() as u32)?;
        half(message::PROCEDURE).write(procedure | IS_NUMBER)?;
        word(message::TRANSFER).write(self.interface + TRANSFER_AT)?;
        word(message::INTERFACE).write(self.interface)?;
        try_call(self.calls, self.runtime, "I_RpcGetBuffer", &[at])?;
        User::<u8>::new(word(message::BUFFER).read()?).write_all(arguments)?;
        try_call(self.calls, self.runtime, "I_RpcSendReceive", &[at])?;
        let len = half(message::BUFFER_LEN).read()? as usize;
        let answer = User::<u8>::new(word(message::BUFFER).read()?).read_all(len);
        try_call(self.calls, self.runtime, "I_RpcFreeBuffer", &[at])?;
        answer
    }
}

fn try_call(
    calls: &UserCalls,
    library: Library,
    function: &str,
    arguments: &[u64],
) -> Result<(), NtStatus> {
    match calls.call(library, function, arguments)? as u32 {
        0 => Ok(()),
        error => {
            tracing::debug!(function, error, "call into Windows failed");
            Err(NtStatus::UNSUCCESSFUL)
        }
    }
}
