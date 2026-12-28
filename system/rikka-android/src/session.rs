use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixDatagram, UnixListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use std::{fs, thread};

use rikka_android_binder::Connection;
use rikka_android_desktop::{Desktop, Screen};
use rikka_android_home::{Home, Release};
use rikka_android_root::{Identities, Layout, SYSTEM, separate, separate_mounts};
use rikka_android_server::{Device, Place, Start, System, receive_logs};
use rikka_android_session::Service;

use crate::custom::Custom;
use crate::desk::Windows;
use crate::entries::Entries;
use crate::keeper::{self, RemoteKeeper};
use crate::process::{become_user, fork};
use crate::requests::Requests;
use crate::system::Android;
use crate::{Begun, Outcome, Wish};

const LOG_SOCKET: &str = "dev/socket/logdw";
const NAMES_SOCKET: &str = "dev/socket/dnsproxyd";
const BINDER: &str = "dev/binderfs/binder";
const ENDS_THREAD: &str = "rikka-android-ends";
/// How long a session stays without anything to do.
const REST: Duration = Duration::from_secs(10);

/// What keeps a session busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Happening {
    /// Something came or went, and it may not be needed any more.
    Changed,
    /// Somebody wants it to end.
    Stopped,
}

/// Puts Android's surroundings up, and does what is wished in them. All its
/// processes end with this call.
pub(crate) fn run(home: &Home, wish: Wish) -> Outcome<u8> {
    let custom = Custom::of_person();
    let place = Place {
        android: home
            .system(&Release::pinned())
            .ok_or("android is not installed")?,
        data: home.data(),
    };
    let root = home.root();
    for folder in [&place.data, &root] {
        fs::create_dir_all(folder)?;
    }
    separate(&Identities::of_person()?)?;
    let first = fork(|| match wish {
        Wish::Program {
            user,
            program,
            arguments,
        } => {
            enter(&place, &root)?;
            let start = Start {
                user,
                groups: Vec::new(),
                program,
                arguments,
            };
            Ok(Android::start(&custom)?.start_program(&start)?.wait()?)
        }
        Wish::Session(begun) => {
            let (requests, remote) = keeper::channel()?;
            let server = fork(|| serve(home, &place, remote, custom.clone(), begun))?;
            separate_mounts()?;
            enter(&place, &root)?;
            keeper::keep(&Android::start(&custom)?, &requests, &server)
        }
    })?;
    Ok(first.wait()?)
}

/// Android's file system, seen from outside through its first process.
fn root_of_parent() -> Outcome<PathBuf> {
    let status = fs::read_to_string("/proc/self/status")?;
    let parent = status.lines().find_map(|line| line.strip_prefix("PPid:"));
    let parent = parent.ok_or("process has no parent")?.trim();
    Ok(Path::new("/proc").join(parent).join("root"))
}

fn enter(place: &Place, root: &Path) -> Outcome<()> {
    let layout = Layout {
        android: place.android.clone(),
        data: place.data.clone(),
    };
    Ok(layout.enter(root)?)
}

/// Answers apps with the rights of the person, and still sees the person's
/// files.
fn serve(
    home: &Home,
    place: &Place,
    remote: keeper::Channel,
    custom: Custom,
    begun: Begun,
) -> Outcome<u8> {
    let (keeper, ends) = RemoteKeeper::connect(remote)?;
    let android = root_of_parent()?;
    let connection = Connection::open(&android.join(BINDER))?;
    rikka_android_resolver::serve(open_socket(&android.join(NAMES_SOCKET))?)?;
    let log = android.join(LOG_SOCKET);
    receive_logs(UnixDatagram::bind(&log)?)?;
    fs::set_permissions(&log, fs::Permissions::from_mode(0o666))?;
    become_user(SYSTEM, &[])?;
    let service = match begun {
        Begun::ByRequest => unsafe { Service::handed(home.clone()) },
        Begun::WithDesktop | Begun::ByHand => Service::bind(home.clone())?,
    };
    let (happening, happenings) = mpsc::channel();
    let desktop = Desktop::connect(happening)?;
    let device = device(desktop.screen(), custom.languages);
    let system = System::start(&connection, place, device, desktop, keeper, Windows)?;
    system.hear_desktop(happenings)?;
    let (change, changes) = mpsc::channel();
    hear_ends(&system, ends, change.clone())?;
    let entries = Entries::of_person()?;
    let followed = Arc::downgrade(&system);
    let listed = home.clone();
    system.follow_apps(move || {
        if let Some(system) = followed.upgrade() {
            entries.follow(&system);
            if let Err(error) = Service::list(&listed, &system.apps()) {
                tracing::error!(%error, "failed to list apps");
            }
        }
    });
    if begun == Begun::WithDesktop {
        system.tell_start();
    }
    let requests = Arc::new(Requests::new(Arc::clone(&system), change));
    let answering = Arc::clone(&requests);
    service.serve(move |request| answering.answer(request))?;
    rest(&changes, &service, || {
        requests.are_open() || system.is_needed()
    })
}

/// Returns once nothing has needed the session for a while.
fn rest(
    changes: &Receiver<Happening>,
    service: &Service,
    is_needed: impl Fn() -> bool,
) -> Outcome<u8> {
    loop {
        let next = match changes.recv_timeout(REST) {
            Err(RecvTimeoutError::Timeout) => {
                if service.end(&is_needed)? {
                    return Ok(0);
                }
                changes.recv()?
            }
            next => next?,
        };
        if next == Happening::Stopped {
            service.end(|| false)?;
            return Ok(0);
        }
    }
}

/// Makes a socket that all programs may connect to.
fn open_socket(path: &Path) -> Outcome<UnixListener> {
    let socket = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o666))?;
    Ok(socket)
}

/// Tells the services which processes end.
fn hear_ends(
    system: &Arc<System>,
    ends: Receiver<i32>,
    change: Sender<Happening>,
) -> std::io::Result<()> {
    let system = Arc::downgrade(system);
    let hear = move || {
        for process in ends {
            let Some(system) = system.upgrade() else {
                return;
            };
            system.process_ended(process);
            if change.send(Happening::Changed).is_err() {
                return;
            }
        }
    };
    thread::Builder::new()
        .name(ENDS_THREAD.to_owned())
        .spawn(hear)
        .map(|_| ())
}

/// What the person's screen is as a device.
fn device(screen: Screen, languages: Vec<String>) -> Device {
    Device {
        width: screen.width,
        height: screen.height,
        density: 160,
        refresh_rate: screen.refresh as f32 / 1000.0,
        languages,
        is_night: false,
        font_scale: 1.0,
    }
}
