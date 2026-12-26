use std::sync::Arc;

use rikka_nt_com::{Class, Guid, HResult, Held, Interface, Outcome, Scratch, hand_out, status_of};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width, call_function, program_name, windows_functions};

use crate::inspect::{
    INSPECTABLE, MANAGER, MANAGER_FOR_USER, NOTIFICATION, give_text, methods, text_of,
};
use crate::{history, notifier, toast};

const FACTORY: Interface = Interface {
    id: Guid::new("00000035-0000-0000-c000-000000000046"),
    extends: &[INSPECTABLE],
    methods: || methods::<MANAGER>(function_table! { ActivateInstance => refuse, }),
};

const STATICS: Interface = Interface {
    id: Guid::new("50ac103f-d235-4598-bbef-98fe4d1a3ad4"),
    extends: &[],
    methods: || {
        methods::<MANAGER>(function_table! {
            CreateToastNotifier => own_notifier,
            CreateToastNotifierWithId => notifier_of,
            GetTemplateContent => template,
        })
    },
};

const STATICS2: Interface = Interface {
    id: Guid::new("7ab93c52-0e48-4750-ba9d-1a4113981847"),
    extends: &[],
    methods: || methods::<MANAGER>(function_table! { get_History => own_history, }),
};

const STATICS4: Interface = Interface {
    id: Guid::new("8f993fd3-e516-45fb-8130-398e93fa52c3"),
    extends: &[],
    methods: || {
        methods::<MANAGER>(function_table! {
            GetForUser => for_user,
            ConfigureNotificationMirroring => ignore,
        })
    },
};

const STATICS5: Interface = Interface {
    id: Guid::new("d6f5f569-d40d-407c-8989-88cab42cfd14"),
    extends: &[],
    methods: || methods::<MANAGER>(function_table! { GetDefault => default, }),
};

const FOR_USER: Interface = Interface {
    id: Guid::new("79ab57f6-43fe-487b-8a7f-99567200ae94"),
    extends: &[INSPECTABLE],
    methods: || {
        methods::<MANAGER_FOR_USER>(function_table! {
            CreateToastNotifier => own_notifier,
            CreateToastNotifierWithId => notifier_of,
            get_History => own_history,
            get_User => no_user,
        })
    },
};

const TOAST_FACTORY: Interface = Interface {
    id: Guid::new("04124b20-82c6-4229-b109-fd9ed4662b53"),
    extends: &[INSPECTABLE],
    methods: || {
        methods::<NOTIFICATION>(function_table! { CreateToastNotification => create_toast, })
    },
};

#[derive(Debug)]
struct Manager;

impl Class for Manager {
    const INTERFACES: &'static [&'static Interface] =
        &[&FACTORY, &STATICS, &STATICS2, &STATICS4, &STATICS5];
}

#[derive(Debug)]
struct ManagerForUser;

impl Class for ManagerForUser {
    const INTERFACES: &'static [&'static Interface] = &[&FOR_USER];
}

#[derive(Debug)]
struct ToastFactory;

impl Class for ToastFactory {
    const INTERFACES: &'static [&'static Interface] = &[&FACTORY, &TOAST_FACTORY];
}

pub(crate) fn factory(class: u64, to: User<u64>) -> u32 {
    let made = || match text_of(class)?.as_str() {
        "Windows.UI.Notifications.ToastNotificationManager" => {
            hand_out(Arc::new(Manager), &FACTORY.id, to)
        }
        "Windows.UI.Notifications.ToastNotification" => {
            hand_out(Arc::new(ToastFactory), &FACTORY.id, to)
        }
        _ => Err(HResult::CLASS_NOT_AVAILABLE),
    };
    status_of(made())
}

fn own_application() -> String {
    let named = || -> Outcome<String> {
        let names = ["GetCurrentProcessExplicitAppUserModelID"];
        let [ask] = windows_functions("shell32.dll", names)?;
        let [free] = windows_functions("combase.dll", ["CoTaskMemFree"])?;
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 8])?;
        let result = HResult(call_function(ask, &[at])? as u32);
        if result.is_failure() {
            return Err(result);
        }
        let text = Width::of_process().read(at)?;
        let name = User::<u16>::new(text).read_text();
        call_function(free, &[text])?;
        Ok(name?)
    };
    named().unwrap_or_else(|_| program_name())
}

fn refuse(_factory: u64, _to: User<u64>) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn own_notifier(_manager: u64, to: User<u64>) -> u32 {
    status_of(notifier::make(own_application(), to))
}

fn notifier_of(_manager: u64, application: u64, to: User<u64>) -> u32 {
    status_of(text_of(application).and_then(|application| notifier::make(application, to)))
}

fn own_history(_manager: u64, to: User<u64>) -> u32 {
    status_of(history::make(own_application(), to))
}

fn for_user(_manager: u64, _user: u64, to: User<u64>) -> u32 {
    status_of(hand_out(Arc::new(ManagerForUser), &FOR_USER.id, to))
}

fn default(_manager: u64, to: User<u64>) -> u32 {
    status_of(hand_out(Arc::new(ManagerForUser), &FOR_USER.id, to))
}

fn ignore(_manager: u64, _mirroring: u32) -> u32 {
    HResult::OK.0
}

fn no_user(_manager: u64, to: User<u64>) -> u32 {
    let done = Width::of_process().write(to.address(), 0);
    status_of(done.map(|()| HResult::OK).map_err(HResult::from))
}

fn create_toast(_factory: u64, content: u64, to: User<u64>) -> u32 {
    status_of(toast::make(content, to))
}

fn template(_manager: u64, kind: u32, to: User<u64>) -> u32 {
    const KINDS: [(&str, bool, usize); 8] = [
        ("ToastImageAndText01", true, 1),
        ("ToastImageAndText02", true, 2),
        ("ToastImageAndText03", true, 2),
        ("ToastImageAndText04", true, 3),
        ("ToastText01", false, 1),
        ("ToastText02", false, 2),
        ("ToastText03", false, 2),
        ("ToastText04", false, 3),
    ];
    const DOCUMENT: &str = "Windows.Data.Xml.Dom.XmlDocument";
    const DOCUMENT_ID: Guid = Guid::new("f7f3a506-1e87-42d6-bcfb-b8c809fa5494");
    const LOADS: Guid = Guid::new("6cd0e74e-ee65-4489-9ebf-ca43e87ba637");
    const LOAD_XML: usize = 6;
    let made = || {
        let (name, has_image, texts) = KINDS
            .get(kind as usize)
            .copied()
            .ok_or(HResult::INVALID_ARGUMENT)?;
        let image = if has_image {
            "<image id=\"1\" src=\"\"/>"
        } else {
            ""
        };
        let texts: String = (1..=texts)
            .map(|id| format!("<text id=\"{id}\"></text>"))
            .collect();
        let xml = format!(
            "<toast><visual><binding template=\"{name}\">{image}{texts}</binding></visual></toast>"
        );
        let [activate] = windows_functions("combase.dll", ["RoActivateInstance"])?;
        let scratch = Scratch::new()?;
        scratch.put(&[0; 24])?;
        let text = |text: &str, place: usize| -> Outcome<u64> {
            let at = scratch.slot::<u64>(place);
            give_text(text, at)?;
            Ok(Width::of_process().read(at.address())?)
        };
        let at = scratch.slot::<u64>(2).address();
        let result = HResult(call_function(activate, &[text(DOCUMENT, 0)?, at])? as u32);
        if result.is_failure() {
            return Err(result);
        }
        let document = Held::adopt(Width::of_process().read(at)?)?;
        document.query(&LOADS)?.call(LOAD_XML, &[text(&xml, 1)?])?;
        document.query(&DOCUMENT_ID)?.give(to)
    };
    status_of(made())
}
