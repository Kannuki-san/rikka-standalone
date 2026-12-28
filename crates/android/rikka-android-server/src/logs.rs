use std::io;
use std::os::unix::net::UnixDatagram;
use std::thread;

const THREAD_NAME: &str = "rikka-android-log";
const LONGEST_ENTRY: usize = 8 * 1024;
const HEADER_LEN: usize = 11;
const EVENTS: [u8; 3] = [2, 5, 6];

const VERBOSE: u8 = 2;
const DEBUG: u8 = 3;
const INFO: u8 = 4;
const WARNING: u8 = 5;

/// Hands what programs write to Android's log on to our own.
pub fn receive_logs(socket: UnixDatagram) -> io::Result<()> {
    thread::Builder::new()
        .name(THREAD_NAME.to_owned())
        .spawn(move || {
            let mut entry = [0; LONGEST_ENTRY];
            while let Ok(len) = socket.recv(&mut entry) {
                note(&entry[..len]);
            }
        })
        .map(|_| ())
}

fn note(entry: &[u8]) {
    let Some((header, body)) = entry.split_at_checked(HEADER_LEN) else {
        return;
    };
    let Some((&priority, body)) = body.split_first() else {
        return;
    };
    if EVENTS.contains(&header[0]) {
        return;
    }
    let mut parts = body.splitn(2, |byte| *byte == 0);
    let mut text = || {
        let part = parts.next().unwrap_or_default();
        String::from_utf8_lossy(part)
            .trim_end_matches(['\0', '\n'])
            .to_owned()
    };
    let (tag, message) = (text(), text());
    let thread = u16::from_le_bytes([header[1], header[2]]);
    macro_rules! entry {
        ($level:ident) => {
            tracing::$level!(target: "rikka_android::app", thread, "{tag}: {message}")
        };
    }
    match priority {
        ..=VERBOSE => entry!(trace),
        DEBUG => entry!(debug),
        INFO => entry!(info),
        WARNING => entry!(warn),
        _ => entry!(error),
    }
}
