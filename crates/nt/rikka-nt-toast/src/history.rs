use std::sync::Arc;

use rikka_nt_com::{Class, Guid, HResult, Interface, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::User;

use crate::delivery;
use crate::inspect::{HISTORY, INSPECTABLE, methods, text_of};

const REMOVES: Interface = Interface {
    id: Guid::new("5caddc63-01d3-4c97-986f-0533483fee14"),
    extends: &[INSPECTABLE],
    methods: || {
        methods::<HISTORY>(function_table! {
            RemoveGroup => remove_group,
            RemoveGroupWithId => remove_group_of,
            RemoveGroupedTagWithId => remove_tag_of,
            RemoveGroupedTag => remove_tag_in_group,
            Remove => remove,
            Clear => clear,
            ClearWithId => clear_of,
        })
    },
};

#[derive(Debug)]
struct History {
    application: String,
}

impl Class for History {
    const INTERFACES: &'static [&'static Interface] = &[&REMOVES];
}

pub(crate) fn make(application: String, to: User<u64>) -> Outcome {
    hand_out(Arc::new(History { application }), &REMOVES.id, to)
}

fn remove_meant(
    history: u64,
    application: Option<u64>,
    tag: Option<u64>,
    group: Option<u64>,
) -> u32 {
    let removed = || {
        let application = match application {
            Some(application) => text_of(application)?,
            None => this::<History>(history)?.application.clone(),
        };
        let tag = tag.map(text_of).transpose()?;
        let group = group.map(text_of).transpose()?;
        delivery::hide(&application, |known_tag, known_group| {
            tag.as_deref().is_none_or(|tag| tag == known_tag)
                && group.as_deref().is_none_or(|group| group == known_group)
        });
        Ok(HResult::OK)
    };
    status_of(removed())
}

fn remove_group(history: u64, group: u64) -> u32 {
    remove_meant(history, None, None, Some(group))
}

fn remove_group_of(history: u64, group: u64, application: u64) -> u32 {
    remove_meant(history, Some(application), None, Some(group))
}

fn remove_tag_of(history: u64, tag: u64, group: u64, application: u64) -> u32 {
    remove_meant(history, Some(application), Some(tag), Some(group))
}

fn remove_tag_in_group(history: u64, tag: u64, group: u64) -> u32 {
    remove_meant(history, None, Some(tag), Some(group))
}

fn remove(history: u64, tag: u64) -> u32 {
    remove_meant(history, None, Some(tag), None)
}

fn clear(history: u64) -> u32 {
    remove_meant(history, None, None, None)
}

fn clear_of(history: u64, application: u64) -> u32 {
    remove_meant(history, Some(application), None, None)
}
