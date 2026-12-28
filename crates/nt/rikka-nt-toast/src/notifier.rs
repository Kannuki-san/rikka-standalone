use std::sync::Arc;

use rikka_nt_com::{Class, Guid, HResult, Interface, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Long, User};

use crate::delivery;
use crate::inspect::{INSPECTABLE, NOTIFIER, methods};
use crate::toast::Toast;

const SHOWS: Interface = Interface {
    id: Guid::new("75927b93-03f3-41ec-91d3-6e5bac1b38e7"),
    extends: &[INSPECTABLE],
    methods: || {
        methods::<NOTIFIER>(function_table! {
            Show => show,
            Hide => hide,
            get_Setting => setting,
            AddToSchedule => refuse,
            RemoveFromSchedule => refuse,
            GetScheduledToastNotifications => refuse,
        })
    },
};

const UPDATES: Interface = Interface {
    id: Guid::new("354389c6-7c01-4bd5-9c20-604340cd2b74"),
    extends: &[],
    methods: || {
        methods::<NOTIFIER>(function_table! {
            UpdateWithTagAndGroup => update_in_group,
            UpdateWithTag => update,
        })
    },
};

const SCHEDULE: Interface = Interface {
    id: Guid::new("ae75a04a-3b0c-51ad-b7e8-b08ab6052549"),
    extends: &[],
    methods: || {
        methods::<NOTIFIER>(function_table! {
            add_ScheduledToastNotificationShowing => add_listener,
            remove_ScheduledToastNotificationShowing => remove_listener,
        })
    },
};

#[derive(Debug)]
struct Notifier {
    application: String,
}

impl Class for Notifier {
    const INTERFACES: &'static [&'static Interface] = &[&SHOWS, &UPDATES, &SCHEDULE];
}

pub(crate) fn make(application: String, to: User<u64>) -> Outcome {
    hand_out(Arc::new(Notifier { application }), &SHOWS.id, to)
}

fn show(notifier: u64, toast: u64) -> u32 {
    let shown = || {
        let notifier = this::<Notifier>(notifier)?;
        delivery::show(&notifier.application, this::<Toast>(toast)?, toast)
    };
    status_of(shown().inspect_err(|error| tracing::warn!(?error, "failed to show notification")))
}

fn hide(_notifier: u64, toast: u64) -> u32 {
    let hidden = || {
        delivery::hide_one(&*this::<Toast>(toast)?);
        Ok(HResult::OK)
    };
    status_of(hidden())
}

fn setting(_notifier: u64, to: User<u32>) -> u32 {
    const ENABLED: u32 = 0;
    status_of(
        to.write(ENABLED)
            .map(|()| HResult::OK)
            .map_err(HResult::from),
    )
}

fn refuse(_notifier: u64, _what: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

const NOT_FOUND: u32 = 2;

fn update_in_group(_notifier: u64, _data: u64, _tag: u64, _group: u64, to: User<u32>) -> u32 {
    status_of(
        to.write(NOT_FOUND)
            .map(|()| HResult::OK)
            .map_err(HResult::from),
    )
}

fn update(_notifier: u64, _data: u64, _tag: u64, to: User<u32>) -> u32 {
    status_of(
        to.write(NOT_FOUND)
            .map(|()| HResult::OK)
            .map_err(HResult::from),
    )
}

fn add_listener(_notifier: u64, _listener: u64, to: User<u64>) -> u32 {
    status_of(to.write(1).map(|()| HResult::OK).map_err(HResult::from))
}

fn remove_listener(_notifier: u64, _token: Long) -> u32 {
    HResult::OK.0
}
