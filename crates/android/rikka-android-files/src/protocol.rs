use bytemuck::{Pod, Zeroable};

pub(crate) const VERSION: u32 = 7;
/// The version of the protocol this is written for.
pub(crate) const MINOR_VERSION: u32 = 38;

pub(crate) const HEADER_LEN: usize = size_of::<Incoming>();
pub(crate) const LARGEST_WRITE: u32 = 1 << 20;
pub(crate) const PAGES: u16 = (LARGEST_WRITE / 4096) as u16;

pub(crate) mod operation {
    pub(crate) const LOOKUP: u32 = 1;
    pub(crate) const FORGET: u32 = 2;
    pub(crate) const GETATTR: u32 = 3;
    pub(crate) const SETATTR: u32 = 4;
    pub(crate) const MKNOD: u32 = 8;
    pub(crate) const MKDIR: u32 = 9;
    pub(crate) const UNLINK: u32 = 10;
    pub(crate) const RMDIR: u32 = 11;
    pub(crate) const RENAME: u32 = 12;
    pub(crate) const OPEN: u32 = 14;
    pub(crate) const READ: u32 = 15;
    pub(crate) const WRITE: u32 = 16;
    pub(crate) const STATFS: u32 = 17;
    pub(crate) const RELEASE: u32 = 18;
    pub(crate) const FSYNC: u32 = 20;
    pub(crate) const FLUSH: u32 = 25;
    pub(crate) const INIT: u32 = 26;
    pub(crate) const OPENDIR: u32 = 27;
    pub(crate) const READDIR: u32 = 28;
    pub(crate) const RELEASEDIR: u32 = 29;
    pub(crate) const FSYNCDIR: u32 = 30;
    pub(crate) const ACCESS: u32 = 34;
    pub(crate) const CREATE: u32 = 35;
    pub(crate) const INTERRUPT: u32 = 36;
    pub(crate) const DESTROY: u32 = 38;
    pub(crate) const BATCH_FORGET: u32 = 42;
    pub(crate) const FALLOCATE: u32 = 43;
    pub(crate) const READDIRPLUS: u32 = 44;
    pub(crate) const RENAME2: u32 = 45;
    pub(crate) const LSEEK: u32 = 46;
}

pub(crate) mod ability {
    pub(crate) const ASYNC_READ: u32 = 1;
    pub(crate) const ATOMIC_O_TRUNC: u32 = 1 << 3;
    pub(crate) const BIG_WRITES: u32 = 1 << 5;
    pub(crate) const AUTO_INVAL_DATA: u32 = 1 << 12;
    pub(crate) const DO_READDIRPLUS: u32 = 1 << 13;
    pub(crate) const READDIRPLUS_AUTO: u32 = 1 << 14;
    pub(crate) const PARALLEL_DIROPS: u32 = 1 << 18;
    pub(crate) const MAX_PAGES: u32 = 1 << 22;
}

pub(crate) mod change {
    pub(crate) const SIZE: u32 = 1 << 3;
    pub(crate) const ACCESSED: u32 = 1 << 4;
    pub(crate) const MODIFIED: u32 = 1 << 5;
    pub(crate) const HANDLE: u32 = 1 << 6;
    pub(crate) const ACCESSED_NOW: u32 = 1 << 7;
    pub(crate) const MODIFIED_NOW: u32 = 1 << 8;
}

macro_rules! messages {
    ($($(#[$note:meta])* $name:ident { $($field:ident: $kind:ty,)* })*) => {
        $(
            $(#[$note])*
            #[repr(C)]
            #[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
            pub(crate) struct $name {
                $(pub(crate) $field: $kind,)*
            }
        )*
    };
}

messages! {
    Incoming {
        len: u32,
        operation: u32,
        unique: u64,
        node: u64,
        user: u32,
        group: u32,
        process: u32,
        extensions: u16,
        padding: u16,
    }
    Outgoing {
        len: u32,
        error: i32,
        unique: u64,
    }
    InitIn {
        major: u32,
        minor: u32,
        most_read_ahead: u32,
        flags: u32,
    }
    InitOut {
        major: u32,
        minor: u32,
        most_read_ahead: u32,
        flags: u32,
        most_background: u16,
        congestion_threshold: u16,
        largest_write: u32,
        time_granularity: u32,
        most_pages: u16,
        map_alignment: u16,
        more_flags: u32,
        most_stacked: u32,
        request_timeout: u16,
        unused: [u16; 11],
    }
    Attributes {
        inode: u64,
        size: u64,
        blocks: u64,
        accessed: u64,
        modified: u64,
        changed: u64,
        accessed_nanoseconds: u32,
        modified_nanoseconds: u32,
        changed_nanoseconds: u32,
        mode: u32,
        links: u32,
        user: u32,
        group: u32,
        device: u32,
        block_len: u32,
        flags: u32,
    }
    AttributesOut {
        valid: u64,
        valid_nanoseconds: u32,
        padding: u32,
        attributes: Attributes,
    }
    Entry {
        node: u64,
        generation: u64,
        entry_valid: u64,
        attributes_valid: u64,
        entry_valid_nanoseconds: u32,
        attributes_valid_nanoseconds: u32,
        attributes: Attributes,
    }
    SetAttributes {
        valid: u32,
        padding: u32,
        handle: u64,
        size: u64,
        lock_owner: u64,
        accessed: u64,
        modified: u64,
        changed: u64,
        accessed_nanoseconds: u32,
        modified_nanoseconds: u32,
        changed_nanoseconds: u32,
        mode: u32,
        unused: u32,
        user: u32,
        group: u32,
        unused_too: u32,
    }
    MakeNode {
        mode: u32,
        device: u32,
        mask: u32,
        padding: u32,
    }
    MakeFolder {
        mode: u32,
        mask: u32,
    }
    Rename {
        folder: u64,
    }
    RenameWithFlags {
        folder: u64,
        flags: u32,
        padding: u32,
    }
    Open {
        flags: u32,
        open_flags: u32,
    }
    Create {
        flags: u32,
        mode: u32,
        mask: u32,
        open_flags: u32,
    }
    Opened {
        handle: u64,
        open_flags: u32,
        backing: i32,
    }
    Read {
        handle: u64,
        offset: u64,
        size: u32,
        read_flags: u32,
        lock_owner: u64,
        flags: u32,
        padding: u32,
    }
    Write {
        handle: u64,
        offset: u64,
        size: u32,
        write_flags: u32,
        lock_owner: u64,
        flags: u32,
        padding: u32,
    }
    Written {
        size: u32,
        padding: u32,
    }
    Release {
        handle: u64,
        flags: u32,
        release_flags: u32,
        lock_owner: u64,
    }
    Sync {
        handle: u64,
        flags: u32,
        padding: u32,
    }
    Access {
        mask: u32,
        padding: u32,
    }
    Allocate {
        handle: u64,
        offset: u64,
        len: u64,
        mode: u32,
        padding: u32,
    }
    Seek {
        handle: u64,
        offset: u64,
        whence: u32,
        padding: u32,
    }
    Sought {
        offset: u64,
    }
    Forget {
        times: u64,
    }
    ForgetSome {
        count: u32,
        unused: u32,
    }
    ForgetOne {
        node: u64,
        times: u64,
    }
    Space {
        blocks: u64,
        free: u64,
        available: u64,
        files: u64,
        free_files: u64,
        block_len: u32,
        longest_name: u32,
        fragment_len: u32,
        padding: u32,
        unused: [u32; 6],
    }
    FolderEntry {
        inode: u64,
        offset: u64,
        name_len: u32,
        kind: u32,
    }
}
