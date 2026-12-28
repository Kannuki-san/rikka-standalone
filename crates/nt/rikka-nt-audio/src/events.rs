use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_com::{Foreign, HResult, Outcome, Scratch, encoded, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Deadline, driver_functions, start_thread, wait_with_event};
use rikka_nt_shared::Mutex;

use crate::endpoint::{Direction, Endpoint};
use crate::engine;
use crate::loudness::Loudness;

const ADDED: usize = 4;
const REMOVED: usize = 5;
const DEFAULT_CHANGED: usize = 6;
const VOLUME_CHANGED: usize = 3;
const ROLES: u64 = 3;

#[derive(Debug)]
struct Listener {
    object: std::sync::Arc<Foreign>,
    device: Option<String>,
}

static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

fn begin() -> Outcome<()> {
    static STARTED: OnceLock<Result<(), NtStatus>> = OnceLock::new();
    engine::changes()?;
    let start = || {
        let functions = driver_functions(function_table! { NotifySound => serve, })?;
        start_thread(functions[0], 0)
    };
    STARTED.get_or_init(start).map_err(HResult::from)
}

fn listen(address: u64, device: Option<String>) -> Outcome {
    let object = Foreign::new(address)?;
    LISTENERS.lock().push(Listener {
        object: object.into(),
        device,
    });
    begin()?;
    Ok(HResult::OK)
}

fn forget(address: u64) -> Outcome {
    let mut listeners = LISTENERS.lock();
    let index = listeners
        .iter()
        .position(|listener| listener.object.address() == address)
        .ok_or(HResult::NOT_FOUND)?;
    let gone = listeners.remove(index);
    drop(listeners);
    if let Some(object) = std::sync::Arc::into_inner(gone.object) {
        object.release();
    }
    Ok(HResult::OK)
}

pub(crate) fn register(_enumerator: u64, client: u64) -> u32 {
    status_of(listen(client, None))
}

pub(crate) fn unregister(_enumerator: u64, client: u64) -> u32 {
    status_of(forget(client))
}

pub(crate) fn register_volume(loudness: u64, callback: u64) -> u32 {
    let done = || {
        let name = this::<Loudness>(loudness)?.name().to_owned();
        listen(callback, Some(name))
    };
    status_of(done())
}

pub(crate) fn unregister_volume(_loudness: u64, callback: u64) -> u32 {
    status_of(forget(callback))
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Scene {
    endpoints: Vec<Endpoint>,
    defaults: [Option<String>; 2],
    volumes: Vec<(String, f32, bool, Vec<f32>)>,
}

impl Scene {
    fn now() -> Outcome<Self> {
        let mut endpoints = Vec::new();
        for direction in Direction::BOTH {
            endpoints.extend(Endpoint::all(direction)?);
        }
        let default = |direction| -> Outcome<Option<String>> {
            Ok(Endpoint::default(direction)?.map(|endpoint| endpoint.id()))
        };
        Ok(Self {
            defaults: [default(Direction::Render)?, default(Direction::Capture)?],
            endpoints,
            volumes: engine::look(|snapshot| {
                snapshot
                    .nodes
                    .iter()
                    .filter(|node| !node.kind.is_stream())
                    .map(|node| {
                        let volume = &node.volume;
                        let levels = volume.channels().iter().map(|channel| channel.cbrt());
                        (
                            node.name.clone(),
                            volume.level(),
                            volume.muted(),
                            levels.collect(),
                        )
                    })
                    .collect()
            })?,
        })
    }
}

fn objects(is_wanted: impl Fn(Option<&str>) -> bool) -> Vec<std::sync::Arc<Foreign>> {
    let listeners = LISTENERS.lock();
    listeners
        .iter()
        .filter(|listener| is_wanted(listener.device.as_deref()))
        .map(|listener| listener.object.clone())
        .collect()
}

fn tell(before: &Scene, after: &Scene, scratch: &Scratch) -> Result<(), NtStatus> {
    let is_in = |scene: &Scene, endpoint: &Endpoint| {
        scene
            .endpoints
            .iter()
            .any(|known| known.name == endpoint.name)
    };
    let mut news: Vec<(usize, Vec<u64>, String)> = Vec::new();
    for endpoint in after.endpoints.iter().filter(|new| !is_in(before, new)) {
        news.push((ADDED, Vec::new(), endpoint.id()));
    }
    for endpoint in before.endpoints.iter().filter(|old| !is_in(after, old)) {
        news.push((REMOVED, Vec::new(), endpoint.id()));
    }
    for (flow, (old, new)) in before.defaults.iter().zip(&after.defaults).enumerate() {
        if let Some(new) = new
            && Some(new) != old.as_ref()
        {
            news.extend(
                (0..ROLES).map(|role| (DEFAULT_CHANGED, vec![flow as u64, role], new.clone())),
            );
        }
    }
    for (method, mut arguments, id) in news {
        arguments.push(scratch.put(&encoded(&id))?);
        for object in objects(|device| device.is_none()) {
            object.call(method, &arguments)?;
        }
    }
    for new in &after.volumes {
        if before.volumes.contains(new) {
            continue;
        }
        let (name, level, is_muted, channels) = new;
        let mut data = vec![0; 16];
        data.extend(u32::from(*is_muted).to_le_bytes());
        data.extend(level.to_le_bytes());
        data.extend((channels.len() as u32).to_le_bytes());
        data.extend(channels.iter().flat_map(|channel| channel.to_le_bytes()));
        let data = scratch.put(&data)?;
        for object in objects(|device| device == Some(name)) {
            object.call(VOLUME_CHANGED, &[data])?;
        }
    }
    Ok(())
}

fn serve(_argument: u64) -> u32 {
    static SEEN: AtomicU64 = AtomicU64::new(0);
    let run = || -> Outcome {
        let changes = engine::changes()?;
        let scratch = Scratch::new()?;
        let mut before = Scene::now()?;
        loop {
            wait_with_event(&[], &changes, Deadline::Never)?;
            let count = engine::change_count();
            if SEEN.swap(count, Ordering::Relaxed) == count {
                continue;
            }
            let after = Scene::now()?;
            if let Err(status) = tell(&before, &after, &scratch) {
                tracing::debug!(%status, "failed to tell of a change of sound");
            }
            before = after;
        }
    };
    status_of(run())
}
