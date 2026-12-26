use std::sync::Arc;

use rikka_nt_com::{Class, Guid, HResult, Held, Interface, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Long, User, Width};
use rikka_nt_shared::Mutex;

use crate::contents::Contents;
use crate::inspect::{INSPECTABLE, NOTIFICATION, give_text, methods, text_from, text_of};

const TOAST: Interface = Interface {
    id: Guid::new("997e2675-059e-4e60-8b06-1760917c8b80"),
    extends: &[INSPECTABLE],
    methods: || {
        methods::<NOTIFICATION>(function_table! {
            get_Content => content,
            put_ExpirationTime => set_kept::<EXPIRATION>,
            get_ExpirationTime => kept::<EXPIRATION>,
            add_Dismissed => add_listener::<DISMISSED>,
            remove_Dismissed => remove_listener,
            add_Activated => add_listener::<ACTIVATED>,
            remove_Activated => remove_listener,
            add_Failed => add_listener::<FAILED>,
            remove_Failed => remove_listener,
        })
    },
};

const TOAST2: Interface = Interface {
    id: Guid::new("9dfb9fd1-143a-490e-90bf-b9fba7132de7"),
    extends: &[],
    methods: || {
        methods::<NOTIFICATION>(function_table! {
            put_Tag => set_text::<TAG>,
            get_Tag => text::<TAG>,
            put_Group => set_text::<GROUP>,
            get_Group => text::<GROUP>,
            put_SuppressPopup => set_number::<IS_QUIET>,
            get_SuppressPopup => flag::<IS_QUIET>,
        })
    },
};

const TOAST3: Interface = Interface {
    id: Guid::new("31e8aed8-8141-4f99-bc0a-c4ed21297d77"),
    extends: &[],
    methods: || {
        methods::<NOTIFICATION>(function_table! {
            get_NotificationMirroring => number::<MIRRORING>,
            put_NotificationMirroring => set_number::<MIRRORING>,
            get_RemoteId => text::<REMOTE>,
            put_RemoteId => set_text::<REMOTE>,
        })
    },
};

const TOAST4: Interface = Interface {
    id: Guid::new("15154935-28ea-4727-88e9-c58680e2d118"),
    extends: &[],
    methods: || {
        methods::<NOTIFICATION>(function_table! {
            get_Data => kept::<DATA>,
            put_Data => set_kept::<DATA>,
            get_Priority => number::<PRIORITY>,
            put_Priority => set_number::<PRIORITY>,
        })
    },
};

const TOAST6: Interface = Interface {
    id: Guid::new("43ebfe53-89ae-5c1e-a279-3aecfe9b6f54"),
    extends: &[],
    methods: || {
        methods::<NOTIFICATION>(function_table! {
            get_ExpiresOnReboot => flag::<ENDS_WITH_SESSION>,
            put_ExpiresOnReboot => set_number::<ENDS_WITH_SESSION>,
        })
    },
};

const SERIALIZER: Guid = Guid::new("5cc5b382-e6dd-4991-abef-06d8d2e7bd0c");
const GET_XML: usize = 6;

const EXPIRATION: usize = 0;
const DATA: usize = 1;
const TAG: usize = 0;
const GROUP: usize = 1;
const REMOTE: usize = 2;
const IS_QUIET: usize = 0;
const MIRRORING: usize = 1;
const PRIORITY: usize = 2;
const ENDS_WITH_SESSION: usize = 3;

pub(crate) const DISMISSED: usize = 0;
pub(crate) const ACTIVATED: usize = 1;
pub(crate) const FAILED: usize = 2;

#[derive(Debug, Default)]
struct State {
    kept: [Option<Arc<Held>>; 2],
    texts: [String; 3],
    numbers: [u32; 4],
    listeners: Vec<(usize, u64, Arc<Held>)>,
    listener_count: u64,
    key: Option<u64>,
}

#[derive(Debug)]
pub(crate) struct Toast {
    content: Held,
    state: Mutex<State>,
}

impl Class for Toast {
    const INTERFACES: &'static [&'static Interface] = &[&TOAST, &TOAST2, &TOAST3, &TOAST4, &TOAST6];
}

pub(crate) fn make(content: u64, to: User<u64>) -> Outcome {
    let toast = Toast {
        content: Held::new(content)?,
        state: Mutex::default(),
    };
    hand_out(Arc::new(toast), &TOAST.id, to)
}

impl Toast {
    pub(crate) fn contents(&self) -> Outcome<Contents> {
        let xml = text_from(&self.content.query(&SERIALIZER)?, GET_XML)?;
        Contents::read(&xml).ok_or(HResult::INVALID_ARGUMENT)
    }

    pub(crate) fn name(&self) -> (String, String) {
        let state = self.state.lock();
        (state.texts[TAG].clone(), state.texts[GROUP].clone())
    }

    pub(crate) fn is_quiet(&self) -> bool {
        self.state.lock().numbers[IS_QUIET] != 0
    }

    pub(crate) fn key(&self) -> Option<u64> {
        self.state.lock().key
    }

    pub(crate) fn set_key(&self, key: u64) {
        self.state.lock().key = Some(key);
    }

    pub(crate) fn listeners(&self, event: usize) -> Vec<Arc<Held>> {
        let state = self.state.lock();
        let wanted = state.listeners.iter().filter(|(kind, ..)| *kind == event);
        wanted.map(|(_, _, listener)| listener.clone()).collect()
    }
}

fn done(object: u64, change: impl FnOnce(&Toast) -> Outcome) -> u32 {
    status_of(this::<Toast>(object).and_then(|toast| change(&toast)))
}

fn content(object: u64, to: User<u64>) -> u32 {
    done(object, |toast| toast.content.give(to))
}

fn set_kept<const PLACE: usize>(object: u64, value: u64) -> u32 {
    done(object, |toast| {
        let value = match value {
            0 => None,
            value => Some(Arc::new(Held::new(value)?)),
        };
        let before = std::mem::replace(&mut toast.state.lock().kept[PLACE], value);
        drop(before);
        Ok(HResult::OK)
    })
}

fn kept<const PLACE: usize>(object: u64, to: User<u64>) -> u32 {
    done(object, |toast| {
        let kept = toast.state.lock().kept[PLACE].clone();
        match kept {
            Some(kept) => kept.give(to),
            None => {
                Width::of_process().write(to.address(), 0)?;
                Ok(HResult::OK)
            }
        }
    })
}

fn set_text<const PLACE: usize>(object: u64, value: u64) -> u32 {
    done(object, |toast| {
        let text = text_of(value)?;
        toast.state.lock().texts[PLACE] = text;
        Ok(HResult::OK)
    })
}

fn text<const PLACE: usize>(object: u64, to: User<u64>) -> u32 {
    done(object, |toast| {
        let text = toast.state.lock().texts[PLACE].clone();
        give_text(&text, to)
    })
}

fn set_number<const PLACE: usize>(object: u64, value: u32) -> u32 {
    done(object, |toast| {
        toast.state.lock().numbers[PLACE] = value & 0xff;
        Ok(HResult::OK)
    })
}

fn number<const PLACE: usize>(object: u64, to: User<u32>) -> u32 {
    done(object, |toast| {
        to.write(toast.state.lock().numbers[PLACE])?;
        Ok(HResult::OK)
    })
}

fn flag<const PLACE: usize>(object: u64, to: User<u8>) -> u32 {
    done(object, |toast| {
        to.write(u8::from(toast.state.lock().numbers[PLACE] != 0))?;
        Ok(HResult::OK)
    })
}

fn add_listener<const EVENT: usize>(object: u64, listener: u64, to: User<u64>) -> u32 {
    done(object, |toast| {
        let listener = Arc::new(Held::new(listener)?);
        let token = {
            let mut state = toast.state.lock();
            state.listener_count += 1;
            let token = state.listener_count;
            state.listeners.push((EVENT, token, listener));
            token
        };
        to.write(token)?;
        Ok(HResult::OK)
    })
}

fn remove_listener(object: u64, Long(token): Long) -> u32 {
    done(object, |toast| {
        let gone = {
            let mut state = toast.state.lock();
            let place = state
                .listeners
                .iter()
                .position(|(_, known, _)| *known == token);
            place.map(|place| state.listeners.remove(place))
        };
        drop(gone);
        Ok(HResult::OK)
    })
}
