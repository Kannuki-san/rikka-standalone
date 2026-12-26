use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::{Either, select};
use pipewire::channel::Sender;
use rikka_nt_com::{HResult, Outcome};
use rikka_nt_kernel::subsystem::{Event, new_event};
use rikka_nt_shared::{Mutex, Private};
use rikka_pipewire::Connection;
use rikka_sound::{Snapshot, Sound};

use crate::result::{DEVICE_INVALIDATED, ENDPOINT_CREATE_FAILED};
use crate::stream::{Link, Request, Shared};

enum Command {
    Open(Box<Request>, Arc<Shared>, SyncSender<Option<u64>>),
    SetActive(u64, bool),
    SetVolumes(u64, Vec<f32>),
    Close(u64),
}

#[derive(Debug)]
pub(crate) struct Handle {
    id: u64,
}

impl Handle {
    pub(crate) fn set_active(&self, is_active: bool) {
        send(Command::SetActive(self.id, is_active));
    }

    pub(crate) fn set_volumes(&self, volumes: Vec<f32>) {
        send(Command::SetVolumes(self.id, volumes));
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        send(Command::Close(self.id));
    }
}

static COMMANDS: OnceLock<Option<Mutex<Sender<Command>>>> = OnceLock::new();

fn commands() -> Option<&'static Mutex<Sender<Command>>> {
    const NAME: &str = "rikka-nt-sound";
    COMMANDS
        .get_or_init(|| {
            let _private = Private::enter();
            let (commands, receiver) = pipewire::channel::channel();
            let (started, is_started) = sync_channel(1);
            let serve = move || {
                let _private = Private::enter();
                let connection = match Connection::open() {
                    Ok(connection) => connection,
                    Err(error) => {
                        tracing::warn!("failed to connect to PipeWire: {error}");
                        let _ = started.send(false);
                        return;
                    }
                };
                let _ = started.send(true);
                let links = RefCell::new(HashMap::new());
                let core = connection.core().clone();
                connection.run_with(receiver, move |command| {
                    perform(&core, &links, command);
                    ControlFlow::Continue(())
                });
            };
            let builder = std::thread::Builder::new().name(NAME.to_owned());
            rikka_nt_shared::spawn(builder, serve).ok()?;
            is_started
                .recv()
                .unwrap_or(false)
                .then(|| Mutex::new(commands))
        })
        .as_ref()
}

fn send(command: Command) {
    let _private = Private::enter();
    if let Some(commands) = commands()
        && commands.lock().send(command).is_err()
    {
        tracing::warn!("sound thread is gone");
    }
}

fn perform(core: &pipewire::core::CoreRc, links: &RefCell<HashMap<u64, Link>>, command: Command) {
    thread_local! {
        static NEXT: Cell<u64> = const { Cell::new(1) };
    }
    let done = match command {
        Command::Open(request, shared, reply) => {
            let made = Link::connect(core, &request, shared)
                .inspect_err(|error| tracing::warn!("failed to open sound stream: {error}"));
            let id = made.ok().map(|link| {
                let id = NEXT.replace(NEXT.get() + 1);
                links.borrow_mut().insert(id, link);
                id
            });
            let _ = reply.send(id);
            Ok(())
        }
        Command::SetActive(id, is_active) => links
            .borrow()
            .get(&id)
            .map_or(Ok(()), |link| link.set_active(is_active)),
        Command::SetVolumes(id, volumes) => links
            .borrow()
            .get(&id)
            .map_or(Ok(()), |link| link.set_volumes(&volumes)),
        Command::Close(id) => {
            links.borrow_mut().remove(&id);
            Ok(())
        }
    };
    if let Err(error) = done {
        tracing::warn!("sound stream refused a change: {error}");
    }
}

pub(crate) fn open(request: Request) -> Outcome<(Handle, Arc<Shared>)> {
    let shared = Arc::new(Shared::new(&request)?);
    let _private = Private::enter();
    let commands = commands().ok_or(DEVICE_INVALIDATED)?;
    let (reply, answer) = sync_channel(1);
    let command = Command::Open(Box::new(request), shared.clone(), reply);
    if commands.lock().send(command).is_err() {
        return Err(DEVICE_INVALIDATED);
    }
    let id = answer.recv().ok().flatten().ok_or(ENDPOINT_CREATE_FAILED)?;
    Ok((Handle { id }, shared))
}

struct Desk {
    sound: Sound,
    changes: Arc<Event>,
    count: Arc<AtomicU64>,
}

static DESK: OnceLock<Option<Desk>> = OnceLock::new();

fn desk() -> Outcome<&'static Desk> {
    const PATIENCE: Duration = Duration::from_secs(2);
    const NAME: &str = "rikka-nt-sound-devices";
    let desk = DESK.get_or_init(|| {
        let changes = Arc::new(new_event(false));
        let _private = Private::enter();
        let sound = Sound::start();
        let mut news = Box::pin(sound.changes());
        let is_known =
            |snapshot: &Snapshot| !snapshot.nodes.is_empty() && snapshot.default_sink.is_some();
        async_io::block_on(async {
            let known = async { while !is_known(&sound.state()) && news.next().await.is_some() {} };
            let end = async_io::Timer::after(PATIENCE);
            if let Either::Right(_) = select(Box::pin(known), end).await {
                tracing::warn!("PipeWire told of no sound device in time");
            }
        });
        let count = Arc::new(AtomicU64::new(0));
        let (bell, counter) = (changes.clone(), count.clone());
        let watch = move || {
            let _private = Private::enter();
            async_io::block_on(async {
                while news.next().await.is_some() {
                    counter.fetch_add(1, Ordering::Release);
                    let _ = bell.set();
                }
            });
        };
        let builder = std::thread::Builder::new().name(NAME.to_owned());
        rikka_nt_shared::spawn(builder, watch).ok()?;
        Some(Desk {
            sound,
            changes,
            count,
        })
    });
    desk.as_ref().ok_or(HResult::NOT_FOUND)
}

pub(crate) fn look<T>(look: impl FnOnce(&Snapshot) -> T) -> Outcome<T> {
    let desk = desk()?;
    let _private = Private::enter();
    let snapshot = desk.sound.state();
    let _shared = Private::leave();
    Ok(look(&snapshot))
}

pub(crate) fn change(change: impl FnOnce(&Sound)) -> Outcome {
    let desk = desk()?;
    let _private = Private::enter();
    change(&desk.sound);
    Ok(HResult::OK)
}

pub(crate) fn changes() -> Outcome<Arc<Event>> {
    desk().map(|desk| desk.changes.clone())
}

pub(crate) fn change_count() -> u64 {
    desk().map_or(0, |desk| desk.count.load(Ordering::Acquire))
}
