use rikka_nt_abi::{Handle, IoStatusBlock, NtStatus, UnicodeString};

use super::super::arguments::{Flag, Reply};
use super::super::fields::Fields;
use crate::cpu::User;
use crate::drivers::{self, FileDeed};
use crate::files::{Attributes, File, FileKind, Listing};
use crate::io::{BlockForm, Progress, Target, Watch};
use crate::objects::read_text;
use crate::session::Session;

use super::{file_object, finish, perform, signal};

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn watch_folder_extended(
    handle: Handle,
    event: Handle,
    routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    to: u64,
    len: u32,
    filter: u32,
    Flag(covers_subtree): Flag,
    class: u32,
) -> Reply {
    const EXTENDED: u32 = 2;
    let object = file_object(handle)?;
    let file = object.expect::<File>()?;
    let disk = file.disk()?;
    if disk.kind() != FileKind::Directory {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let watch = {
        let known = disk.watch.lock().clone();
        match known {
            Some(known) => known,
            None => {
                let made = Watch::start(disk.path(), filter, covers_subtree, class == EXTENDED)?;
                disk.watch.lock().insert(made).clone()
            }
        }
    };
    let target = Target {
        event,
        routine,
        context,
        block,
        form: BlockForm::Wrapped,
        to,
        len: len as usize,
    };
    perform(file, target, |request| {
        watch.wait(request);
        Ok(Progress::Pending)
    })
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn watch_folder(
    handle: Handle,
    event: Handle,
    routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    to: u64,
    len: u32,
    filter: u32,
    covers_subtree: Flag,
) -> Reply {
    const BASIC: u32 = 1;
    watch_folder_extended(
        handle,
        event,
        routine,
        context,
        block,
        to,
        len,
        filter,
        covers_subtree,
        BASIC,
    )
}

const RESTART_SCAN: u32 = 1;
const SINGLE_ENTRY: u32 = 2;

#[derive(Clone, Copy, Debug)]
enum Number {
    None,
    Plain,
    Long,
    Tagged,
    Both,
}

#[derive(Clone, Copy, Debug)]
enum Entries {
    Names,
    Described {
        has_tag: bool,
        has_short_name: bool,
        number: Number,
    },
}

impl Entries {
    fn of(class: u32) -> Result<Self, NtStatus> {
        const NAMES: u32 = 12;
        let (has_tag, has_short_name, number) = match class {
            NAMES => return Ok(Self::Names),
            1 => (false, false, Number::None),
            2 => (true, false, Number::None),
            3 => (true, true, Number::None),
            37 => (true, true, Number::Plain),
            38 => (true, false, Number::Plain),
            60 => (true, false, Number::Long),
            63 => (true, true, Number::Long),
            78 => (true, false, Number::Tagged),
            79 => (true, true, Number::Tagged),
            80 => (true, false, Number::Both),
            81 => (true, true, Number::Both),
            class => {
                tracing::warn!(class, "unknown way to list folder");
                return Err(NtStatus::INVALID_INFO_CLASS);
            }
        };
        Ok(Self::Described {
            has_tag,
            has_short_name,
            number,
        })
    }

    fn has_short_names(self) -> bool {
        matches!(
            self,
            Self::Described {
                has_short_name: true,
                ..
            }
        )
    }

    fn describe(
        self,
        name: &str,
        attributes: &Attributes,
        short_name: impl FnOnce() -> Option<String>,
    ) -> Vec<u8> {
        const SHORT_NAME_LEN: usize = 12;
        let units: Vec<u16> = name.encode_utf16().collect();
        let name_len = units.len() as u32 * 2;
        let start = Fields::default().half(0).half(0);
        let fields = match self {
            Self::Names => start.half(name_len),
            Self::Described {
                has_tag,
                has_short_name,
                number,
            } => {
                let mut fields = start
                    .word(attributes.created as u64)
                    .word(attributes.accessed as u64)
                    .word(attributes.written as u64)
                    .word(attributes.changed as u64)
                    .word(attributes.len)
                    .word(attributes.allocated)
                    .half(attributes.flags)
                    .half(name_len);
                if has_tag {
                    let is_apart = matches!(number, Number::None | Number::Plain);
                    fields = fields.half(if is_apart { attributes.tag } else { 0 });
                }
                let index = attributes.index;
                fields = match number {
                    Number::None | Number::Plain => fields,
                    Number::Long => fields.half(attributes.tag).word(index).word(0),
                    Number::Tagged => fields.half(attributes.tag).word(index),
                    Number::Both => fields.half(attributes.tag).word(index).word(index).word(0),
                };
                if has_short_name {
                    let short: Vec<u16> = short_name().unwrap_or_default().encode_utf16().collect();
                    let empty = std::iter::repeat_n(0, SHORT_NAME_LEN - short.len());
                    let len = short.len() as u8 * 2;
                    fields = short
                        .into_iter()
                        .chain(empty)
                        .fold(fields.byte(len), Fields::short);
                }
                match number {
                    Number::Plain => fields.word(index),
                    _ => fields,
                }
            }
        };
        units.into_iter().fold(fields, Fields::short).into_bytes()
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn query_directory_extended(
    handle: Handle,
    event: Handle,
    _routine: u64,
    _context: u64,
    block: User<IoStatusBlock>,
    to: User<u8>,
    len: u32,
    class: u32,
    flags: u32,
    pattern: User<UnicodeString>,
) -> Reply {
    let object = file_object(handle)?;
    let file = object.expect::<File>()?.disk()?;
    if file.kind() != FileKind::Directory {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let entries = Entries::of(class)?;
    let volume = &Session::current().volume;
    let (names, layers) = (volume.names(), volume.layers());
    let mut listing = file.listing.lock();
    let is_first = listing.is_none();
    let listing = match &mut *listing {
        Some(listing) => {
            if flags & RESTART_SCAN != 0 {
                listing.restart();
            }
            listing
        }
        empty => {
            let pattern = pattern.given().map(read_text).transpose()?;
            empty.insert(Listing::search(
                &file.path(),
                &pattern.unwrap_or_default(),
                names,
            )?)
        }
    };
    if listing.is_empty() && is_first {
        return finish(block, NtStatus::NO_SUCH_FILE, 0);
    }
    let len = len as usize;
    let wants_many = listing.is_long() && entries.has_short_names();
    let short_names = wants_many.then(|| names.all_short_names(layers, &file.path()));
    let mut output: Vec<u8> = Vec::new();
    let mut last = None;
    while let Some(entry) = listing.peek() {
        let short_name = || match &short_names {
            Some(short_names) => short_names.get(&entry.name).cloned(),
            None => names.short_name(layers, &file.path(), &entry.name),
        };
        let record = entries.describe(&entry.name, &entry.attributes, short_name);
        let at = output.len().next_multiple_of(8);
        if at + record.len() > len {
            if last.is_none() {
                return finish(block, NtStatus::BUFFER_OVERFLOW, 0);
            }
            break;
        }
        output.resize(at, 0);
        output.extend(record);
        if let Some(last) = last.replace(at) {
            let next = (at - last) as u32;
            output[last..last + 4].copy_from_slice(&next.to_le_bytes());
        }
        listing.advance();
        if flags & SINGLE_ENTRY != 0 {
            break;
        }
    }
    if last.is_none() {
        return finish(block, NtStatus::NO_MORE_FILES, 0);
    }
    to.write_all(&output)?;
    let deed = FileDeed::List {
        to: to.address(),
        len: output.len() as u64,
        class,
    };
    drivers::file_used(object.expect::<File>()?, deed)?;
    signal(event)?;
    finish(block, NtStatus::SUCCESS, output.len() as u64)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) fn query_directory(
    handle: Handle,
    event: Handle,
    routine: u64,
    context: u64,
    block: User<IoStatusBlock>,
    to: User<u8>,
    len: u32,
    class: u32,
    Flag(is_single): Flag,
    pattern: User<UnicodeString>,
    Flag(restarts): Flag,
) -> Reply {
    let mut flags = 0;
    if is_single {
        flags |= SINGLE_ENTRY;
    }
    if restarts {
        flags |= RESTART_SCAN;
    }
    query_directory_extended(
        handle, event, routine, context, block, to, len, class, flags, pattern,
    )
}
