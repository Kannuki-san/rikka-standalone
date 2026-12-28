use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixDatagram, UnixListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::{fs, thread};

use rikka_android_binder::Connection;
use rikka_android_desktop::{Desktop, Screen};
use rikka_android_root::{Identities, Layout, SYSTEM, separate, separate_mounts};
use rikka_android_server::{Device, Start, System, receive_logs};

use crate::custom::Custom;
use crate::keeper::{self, RemoteKeeper};
use crate::place::Place;
use crate::process::{become_user, fork};
use crate::system::Android;
use crate::{Outcome, Wish};

const LOG_SOCKET: &str = "dev/socket/logdw";
const NAMES_SOCKET: &str = "dev/socket/dnsproxyd";
const BINDER: &str = "dev/binderfs/binder";
const ENDS_THREAD: &str = "rikka-android-ends";

/// Puts Android's surroundings up, and does what is wished in them. All its
/// processes end with this call.
pub(crate) fn run(place: &Place, wish: Wish) -> Outcome<u8> {
    let custom = Custom::of_person();
    separate(&Identities::of_person()?)?;
    let first = fork(|| match wish {
        Wish::Program {
            user,
            program,
            arguments,
        } => {
            enter(place)?;
            let start = Start {
                user,
                groups: Vec::new(),
                program,
                arguments,
            };
            Ok(Android::start(&custom)?.start_program(&start)?.wait()?)
        }
        Wish::Apps {
            uninstall,
            install,
            open,
        } => {
            let (requests, remote) = keeper::channel()?;
            let server = fork(|| {
                serve(
                    place,
                    remote,
                    custom.clone(),
                    &uninstall,
                    &install,
                    open.as_deref(),
                )
            })?;
            separate_mounts()?;
            enter(place)?;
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

fn enter(place: &Place) -> Outcome<()> {
    let layout = Layout {
        android: place.android.clone(),
        data: place.data.clone(),
    };
    Ok(layout.enter(&place.root)?)
}

/// Answers apps with the rights of the person, and still sees the person's
/// files.
fn serve(
    place: &Place,
    remote: keeper::Channel,
    custom: Custom,
    uninstall: &[String],
    install: &[PathBuf],
    open: Option<&str>,
) -> Outcome<u8> {
    let (keeper, ends) = RemoteKeeper::connect(remote)?;
    let android = root_of_parent()?;
    let connection = Connection::open(&android.join(BINDER))?;
    rikka_android_resolver::serve(open_socket(&android.join(NAMES_SOCKET))?)?;
    let log = android.join(LOG_SOCKET);
    receive_logs(UnixDatagram::bind(&log)?)?;
    fs::set_permissions(&log, fs::Permissions::from_mode(0o666))?;
    become_user(SYSTEM, &[])?;
    let place = rikka_android_server::Place {
        android: place.android.clone(),
        data: place.data.clone(),
    };
    let (happening, happenings) = mpsc::channel();
    let desktop = Desktop::connect(happening)?;
    let device = device(desktop.screen(), custom.languages);
    let system = System::start(&connection, &place, device, desktop, keeper)?;
    system.hear_desktop(happenings)?;
    for package in uninstall {
        system.uninstall(package)?;
        println!("removed {package}");
    }
    for file in install {
        println!("installed {}", system.install(file)?);
    }
    let Some(package) = open else {
        return Ok(0);
    };
    system.open(package)?;
    hear_ends(&system, ends)
}

/// Makes a socket that all programs may connect to.
fn open_socket(path: &Path) -> Outcome<UnixListener> {
    let socket = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o666))?;
    Ok(socket)
}

/// Tells the services which processes end, until there are none left.
fn hear_ends(system: &Arc<System>, ends: Receiver<i32>) -> Outcome<u8> {
    let hearing = Arc::clone(system);
    let hear = move || {
        for process in ends {
            hearing.process_ended(process);
            if !hearing.has_processes() {
                break;
            }
        }
    };
    let ends = thread::Builder::new()
        .name(ENDS_THREAD.to_owned())
        .spawn(hear)?;
    ends.join().map_err(|_| "services failed")?;
    Ok(0)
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
