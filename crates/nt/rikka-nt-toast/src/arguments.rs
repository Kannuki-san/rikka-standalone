use rikka_nt_com::{Class, Guid, HResult, Interface, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width};

use crate::inspect::{ACTIVATED, DISMISSED, INSPECTABLE, give_text, methods};

const ACTIVATED_ARGUMENTS: Interface = Interface {
    id: Guid::new("e3bf92f3-c197-436f-8265-0625824f8dac"),
    extends: &[INSPECTABLE],
    methods: || methods::<ACTIVATED>(function_table! { get_Arguments => arguments, }),
};

const ACTIVATED_ARGUMENTS2: Interface = Interface {
    id: Guid::new("ab7da512-cc61-568e-81be-304ac31038fa"),
    extends: &[],
    methods: || methods::<ACTIVATED>(function_table! { get_UserInput => input, }),
};

const DISMISSED_ARGUMENTS: Interface = Interface {
    id: Guid::new("3f89d935-d9cb-4538-a0f0-ffe7659938f8"),
    extends: &[INSPECTABLE],
    methods: || methods::<DISMISSED>(function_table! { get_Reason => reason, }),
};

#[derive(Debug)]
pub(crate) struct Activated(pub(crate) String);

impl Class for Activated {
    const INTERFACES: &'static [&'static Interface] =
        &[&ACTIVATED_ARGUMENTS, &ACTIVATED_ARGUMENTS2];
}

#[derive(Clone, Copy, Debug)]
#[repr(u32)]
pub(crate) enum Reason {
    Canceled = 0,
    TimedOut = 2,
}

#[derive(Debug)]
pub(crate) struct Dismissed(pub(crate) Reason);

impl Class for Dismissed {
    const INTERFACES: &'static [&'static Interface] = &[&DISMISSED_ARGUMENTS];
}

fn arguments(object: u64, to: User<u64>) -> u32 {
    status_of(this::<Activated>(object).and_then(|activated| give_text(&activated.0, to)))
}

fn input(_object: u64, to: User<u64>) -> u32 {
    let done = Width::of_process().write(to.address(), 0);
    status_of(done.map(|()| HResult::OK).map_err(HResult::from))
}

fn reason(object: u64, to: User<u32>) -> u32 {
    let done = || {
        let dismissed = this::<Dismissed>(object)?;
        to.write(dismissed.0 as u32)?;
        Ok(HResult::OK)
    };
    status_of(done())
}
