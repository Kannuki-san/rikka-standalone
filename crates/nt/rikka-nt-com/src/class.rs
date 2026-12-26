use std::sync::Arc;

use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::User;

use crate::object::{Class, Interface, hand_out, this};
use crate::{Guid, HResult, Outcome, status_of};

/// Makes an object with the interface it is asked for.
pub type Factory = fn(&Guid, User<u64>) -> Outcome;

const CLASS_FACTORY: Interface = Interface {
    id: Guid::new("00000001-0000-0000-c000-000000000046"),
    extends: &[],
    methods: || {
        function_table! {
            CreateInstance => create_instance,
            LockServer => lock_server,
        }
        .to_vec()
    },
};

#[derive(Debug)]
struct ClassObject(Factory);

impl Class for ClassObject {
    const INTERFACES: &'static [&'static Interface] = &[&CLASS_FACTORY];
}

/// Gives a program what it makes objects of a class with, as
/// `DllGetClassObject` does.
///
/// # Errors
///
/// Fails when `to` cannot be written or another interface is asked for.
pub fn class_object(factory: Factory, id: &Guid, to: User<u64>) -> Outcome {
    hand_out(Arc::new(ClassObject(factory)), id, to)
}

fn create_instance(object: u64, outer: u64, id: User<Guid>, to: User<u64>) -> u32 {
    let made = || {
        if outer != 0 {
            return Err(HResult::NO_AGGREGATION);
        }
        this::<ClassObject>(object)?.0(&id.read()?, to)
    };
    status_of(made())
}

fn lock_server(_object: u64, _is_locked: bool) -> u32 {
    HResult::OK.0
}
