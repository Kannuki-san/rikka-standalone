use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::User;
use rikka_nt_shader::{Component, Element, Interface};

use super::fields::{Address, Request, requests};
use crate::kmt::structures;

structures! {
    SignatureEntry {
        system_value: u32,
        register: u32,
        mask: u32,
        component: u32,
        precision: u32,
    }
}

requests! {
    StageSignatures {
        inputs: Address,
        input_count: u32,
        outputs: Address,
        output_count: u32,
    }
    TessellationSignatures {
        stage: StageSignatures,
        patch: Address,
        patch_count: u32,
    }
}

fn elements(Address(at): Address, count: u32) -> Result<Vec<Element>, NtStatus> {
    let entries = User::<SignatureEntry>::new(at);
    (0..count as usize)
        .map(|index| {
            let entry = entries.at(index).read()?;
            Ok(Element {
                system_value: entry.system_value,
                register: entry.register,
                mask: entry.mask as u8,
                component: match entry.component {
                    1 => Component::Unsigned,
                    2 => Component::Signed,
                    _ => Component::Float,
                },
            })
        })
        .collect()
}

fn interface_of(signatures: &StageSignatures) -> Result<Interface, NtStatus> {
    Ok(Interface {
        inputs: elements(signatures.inputs, signatures.input_count)?,
        outputs: elements(signatures.outputs, signatures.output_count)?,
        patch: Vec::new(),
    })
}

pub(in crate::driver) fn stage_interface(
    at: Request<StageSignatures>,
) -> Result<Interface, NtStatus> {
    match at.given() {
        Some(at) => interface_of(&at.read()?),
        None => Ok(Interface::default()),
    }
}

pub(in crate::driver) fn patch_interface(
    at: Request<TessellationSignatures>,
) -> Result<Interface, NtStatus> {
    let signatures = at.read()?;
    Ok(Interface {
        patch: elements(signatures.patch, signatures.patch_count)?,
        ..interface_of(&signatures.stage)?
    })
}

pub(in crate::driver) fn read_code(at: User<u32>) -> Result<Vec<u32>, NtStatus> {
    const LONGEST: u32 = 1 << 24;
    let len = at.at(1).read()?.min(LONGEST);
    let mut bytes = vec![0; len as usize * 4];
    rikka_nt_kernel::subsystem::copy_in(at.address(), &mut bytes)?;
    Ok(bytes
        .as_chunks()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect())
}
