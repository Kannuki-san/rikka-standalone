macro_rules! structures {
    ($($(#[$note:meta])* $name:ident { $($field:ident: $kind:ty,)* })*) => {
        $(
            $(#[$note])*
            #[derive(Clone, Copy, Debug)]
            #[repr(C)]
            pub(crate) struct $name {
                $(pub(crate) $field: $kind,)*
            }

            unsafe impl rikka_nt_abi::Plain for $name {}
        )*
    };
}

pub(crate) use structures;

structures! {
    AdapterInformation {
        adapter: u32,
        identifier: [u32; 2],
        source_count: u32,
        prefers_precise_regions: u32,
    }
    EnumerateAdapters {
        count: u32,
        padding: u32,
        adapters: u64,
    }
    OpenByIdentifier {
        identifier: [u32; 2],
        adapter: u32,
    }
    OpenByName {
        name: u64,
        adapter: u32,
        identifier: [u32; 2],
        padding: u32,
    }
    OpenByContext {
        context: u64,
        adapter: u32,
        identifier: [u32; 2],
        source: u32,
    }
    QueryAdapter {
        adapter: u32,
        question: u32,
        data: u64,
        len: u32,
        padding: u32,
    }
    QueryMemory {
        process: u64,
        adapter: u32,
        is_shared: u32,
        budget: u64,
        used: u64,
        reserved: u64,
        reservable: u64,
        physical: u32,
        padding: u32,
    }
    QueryFeature {
        adapter: u32,
        feature: u32,
        version: u16,
        flags: u16,
    }
}
