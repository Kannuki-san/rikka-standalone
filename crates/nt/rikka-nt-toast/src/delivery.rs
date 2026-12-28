use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use rikka_notify::{DEFAULT_ACTION, Icon, Notification, Timeout, Urgency};
use rikka_nt_abi::NtStatus;
use rikka_nt_com::{Guid, HResult, Held, Made, Outcome, Scratch};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Width, call_function, driver_functions, host_path, program_name, registry_value, start_thread,
    user_registry_key, windows_functions,
};
use rikka_nt_shared::{Condvar, Mutex, Private};
use rikka_nt_taskbar::{Board, Told};

use crate::arguments::{Activated, Dismissed, Reason};
use crate::contents::Contents;
use crate::toast::{ACTIVATED, DISMISSED, FAILED, Toast};

#[derive(Clone, Debug)]
struct Shown {
    toast: Arc<Toast>,
    object: Arc<Held>,
    application: String,
    contents: Contents,
}

#[derive(Default)]
struct State {
    shown: HashMap<u64, Shown>,
    news: VecDeque<(u64, Told)>,
    made: u64,
}

struct Desk {
    state: Mutex<State>,
    arrived: Condvar,
    board: Board,
}

static DESK: OnceLock<Desk> = OnceLock::new();

fn desk() -> Outcome<&'static Desk> {
    if let Some(desk) = DESK.get() {
        return Ok(desk);
    }
    let fresh = Desk {
        state: Mutex::default(),
        arrived: Condvar::default(),
        board: Board::new(|key, told| {
            let _shared = Private::leave();
            if let Some(desk) = DESK.get() {
                desk.state.lock().news.push_back((key, told));
                desk.arrived.notify_all();
            }
        }),
    };
    if DESK.set(fresh).is_ok() {
        let routine = driver_functions(function_table! { ToastEvents => deliver, })?[0];
        start_thread(routine, 0)?;
    }
    DESK.get().ok_or(HResult::FAILED)
}

fn registered(application: &str, name: &str) -> Option<String> {
    let key = format!("Software\\Classes\\AppUserModelId\\{application}");
    let machine = format!("\\REGISTRY\\MACHINE\\{key}");
    let found =
        registry_value(&user_registry_key(&key), name).or_else(|| registry_value(&machine, name));
    let (_, bytes) = found?;
    let units: Vec<u16> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .take_while(|unit| *unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units)).filter(|text| !text.is_empty())
}

fn picture_path(address: &str) -> Option<String> {
    let path = match address.split_once("://") {
        Some(("file", path)) => path.trim_start_matches('/').to_owned(),
        Some(_) => return None,
        None => address.to_owned(),
    };
    let path = host_path(&path.replace('/', "\\"));
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

fn notification_of(application: &str, contents: &Contents, is_quiet: bool) -> Notification {
    let name = registered(application, "DisplayName").unwrap_or_else(program_name);
    let title = if contents.title.is_empty() {
        name.clone()
    } else {
        contents.title.clone()
    };
    let mut notification = Notification::new(title)
        .app_name(name)
        .body(contents.body.clone())
        .default_action(String::new())
        .transient(false)
        .urgency(if contents.is_urgent {
            Urgency::Critical
        } else if is_quiet {
            Urgency::Low
        } else {
            Urgency::Normal
        });
    if contents.is_urgent {
        notification = notification.timeout(Timeout::Never);
    }
    for (index, action) in contents.actions.iter().enumerate() {
        notification = notification.action(index.to_string(), action.label.clone());
    }
    let icon = contents.picture.as_deref().and_then(picture_path);
    let icon = icon
        .or_else(|| registered(application, "IconUri").and_then(|address| picture_path(&address)));
    match icon {
        Some(icon) => notification.icon(Icon::named(icon)),
        None => notification,
    }
}

pub(crate) fn show(application: &str, toast: Arc<Toast>, object: u64) -> Outcome {
    let contents = toast.contents()?;
    let desk = desk()?;
    let object = Arc::new(Held::new(object)?);
    let name = toast.name();
    let key = {
        let mut state = desk.state.lock();
        let is_same = |shown: &Shown| {
            !name.0.is_empty() && shown.application == application && shown.toast.name() == name
        };
        let same = state.shown.iter().find(|(_, shown)| is_same(shown));
        match toast.key().or(same.map(|(key, _)| *key)) {
            Some(key) => key,
            None => {
                state.made += 1;
                state.made
            }
        }
    };
    toast.set_key(key);
    let notification = notification_of(application, &contents, toast.is_quiet());
    let shown = Shown {
        toast,
        object,
        application: application.to_owned(),
        contents,
    };
    let before = desk.state.lock().shown.insert(key, shown);
    drop(before);
    desk.board.show(key, notification);
    Ok(HResult::OK)
}

pub(crate) fn hide(application: &str, is_meant: impl Fn(&str, &str) -> bool) {
    let Some(desk) = DESK.get() else {
        return;
    };
    let keys: Vec<u64> = {
        let state = desk.state.lock();
        let meant = state.shown.iter().filter(|(_, shown)| {
            let (tag, group) = shown.toast.name();
            shown.application == application && is_meant(&tag, &group)
        });
        meant.map(|(key, _)| *key).collect()
    };
    for key in keys {
        desk.board.hide(key);
    }
}

pub(crate) fn hide_one(toast: &Toast) {
    if let (Some(key), Some(desk)) = (toast.key(), DESK.get()) {
        desk.board.hide(key);
    }
}

fn deliver(_argument: u64) -> u32 {
    const MULTITHREADED: u64 = 0;
    let started = windows_functions("combase.dll", ["CoInitializeEx"]);
    if let Ok([initialize]) = started
        && let Err(status) = call_function(initialize, &[0, MULTITHREADED])
    {
        tracing::warn!(%status, "failed to prepare thread for notifications");
    }
    let Some(desk) = DESK.get() else {
        return 0;
    };
    loop {
        let (shown, told) = {
            let state = desk.state.lock();
            let is_empty = |state: &mut State| state.news.is_empty();
            let mut state = desk.arrived.wait_while(state, is_empty);
            let Some((key, told)) = state.news.pop_front() else {
                continue;
            };
            let is_over = matches!(told, Told::TimedOut | Told::Dismissed | Told::Failed);
            let shown = if is_over {
                state.shown.remove(&key)
            } else {
                state.shown.get(&key).cloned()
            };
            (shown, told)
        };
        if let Some(shown) = shown
            && let Err(error) = shown.tell(&told)
        {
            tracing::debug!(?error, ?told, "program did not hear of notification");
        }
    }
}

impl Shown {
    fn tell(&self, told: &Told) -> Outcome<()> {
        match told {
            Told::Shown => Ok(()),
            Told::Chosen(action) => {
                let chosen = action.parse().ok().filter(|_| action != DEFAULT_ACTION);
                let chosen = chosen.and_then(|index: usize| self.contents.actions.get(index));
                let arguments = chosen.map_or(&self.contents.launch, |action| &action.arguments);
                let event = Made::new(Arc::new(Activated(arguments.clone())))?;
                self.raise(ACTIVATED, event.interface(0))?;
                self.activate(arguments)
            }
            Told::TimedOut => self.dismissed(Reason::TimedOut),
            Told::Dismissed => self.dismissed(Reason::Canceled),
            Told::Failed => self.raise(FAILED, 0),
        }
    }

    fn dismissed(&self, reason: Reason) -> Outcome<()> {
        let event = Made::new(Arc::new(Dismissed(reason)))?;
        self.raise(DISMISSED, event.interface(0))
    }

    fn raise(&self, event: usize, arguments: u64) -> Outcome<()> {
        const INVOKE: usize = 3;
        for listener in self.toast.listeners(event) {
            listener.call(INVOKE, &[self.object.address(), arguments])?;
        }
        Ok(())
    }

    fn activate(&self, arguments: &str) -> Outcome<()> {
        const CALLBACK: Guid = Guid::new("53e31837-6600-4a81-9395-75cffe746f94");
        const LOCAL_SERVER: u64 = 4;
        const ACTIVATE: usize = 3;
        let Some(class) = registered(&self.application, "CustomActivator") else {
            return Ok(());
        };
        let class = Guid::new(class.trim_matches(['{', '}']));
        let [create] = windows_functions("combase.dll", ["CoCreateInstance"])?;
        let (ids, to) = (Scratch::new()?, Scratch::new()?);
        let ids = ids.put(&[class.0, CALLBACK.0].concat())?;
        let at = to.put(&[0; 8])?;
        let created = call_function(create, &[ids, 0, LOCAL_SERVER, ids + 16, at])?;
        if HResult(created as u32).is_failure() {
            return Err(HResult(created as u32));
        }
        let callback = Held::adopt(Width::of_process().read(at)?)?;
        let texts = Scratch::new()?;
        let put = |text: &str, place: usize| -> Result<u64, NtStatus> {
            let units: Vec<u16> = text.encode_utf16().take(HALF - 1).chain([0]).collect();
            let at = texts.slot::<u16>(place * HALF);
            at.write_all(&units)?;
            Ok(at.address())
        };
        const HALF: usize = Scratch::LEN / size_of::<u16>() / 2;
        let given = [put(&self.application, 0)?, put(arguments, 1)?, 0, 0];
        callback.call(ACTIVATE, &given)?;
        Ok(())
    }
}
