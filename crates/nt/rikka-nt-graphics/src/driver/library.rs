use rikka_nt_kernel::subsystem::{Card, Library, LibraryFunction};

use super::{adapter, d3d9, d3d11, d3d12, function_table};

/// The driver of the card, whose functions the runtimes find by name, and what
/// they load to draw without one.
#[must_use]
pub fn driver_libraries() -> [Library; 2] {
    const PRIVATE_ORDINAL: u16 = 199;
    crate::shared::prepare();
    let private = function_table! {
        PrivateRequest => d3d11::private_request,
    };
    let mut stand_in = library("d3d10warp.dll");
    stand_in.exports.push(LibraryFunction {
        name: None,
        ordinal: PRIVATE_ORDINAL,
        function: private[0],
    });
    [library("rikkaumd.dll"), stand_in]
}

fn library(name: &'static str) -> Library {
    let functions = function_table! {
        OpenAdapter10_2 => adapter::open,
        OpenAdapter12 => d3d12::open,
        OpenAdapter => d3d9::open,
    };
    Library {
        name,
        exports: (1..)
            .zip(functions)
            .map(|(ordinal, function)| LibraryFunction {
                name: Some(function.name),
                ordinal,
                function: *function,
            })
            .collect(),
        imports: Vec::new(),
        version: Card::all().first().map(|card| card.driver_version),
    }
}
