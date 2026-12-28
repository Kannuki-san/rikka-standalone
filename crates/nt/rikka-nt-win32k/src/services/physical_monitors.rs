use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use rikka_ddc::{Bus, Error, Vcp};
use rikka_nt_abi::{NtStatus, UnicodeString};
use rikka_nt_kernel::subsystem::{DONE, Reply, User};
use rikka_nt_shared::Private;
use rikka_sync::Mutex;

const INVALID_PARAMETER: NtStatus = NtStatus(0xc000_000d);
const NO_DDC: NtStatus = NtStatus(0xc01e_0581);
const FAILED_TO_SEND: NtStatus = NtStatus(0xc01e_0582);
const NO_SUCH_CODE: NtStatus = NtStatus(0xc01e_0584);
const INVALID_HANDLE: NtStatus = NtStatus(0xc01e_058c);
const NOT_SUPPORTED: NtStatus = NtStatus(0xc01e_0588);

static HANDLES: Mutex<(u64, Vec<u64>)> = Mutex::new((0, Vec::new()));

fn cable() -> &'static Mutex<Option<Bus>> {
    static CABLE: OnceLock<Mutex<Option<Bus>>> = OnceLock::new();
    CABLE.get_or_init(|| {
        let _private = Private::enter();
        Mutex::new(find_cable())
    })
}

fn find_cable() -> Option<Bus> {
    const CONNECTORS: &str = "/sys/class/drm";
    const DEVICES: &str = "/dev";
    const EDID_BLOCK: usize = 128;
    let entries = |folder: &str| -> Vec<PathBuf> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
        paths.sort();
        paths
    };
    let identities: Vec<Vec<u8>> = entries(CONNECTORS)
        .iter()
        .filter_map(|connector| fs::read(connector.join("edid")).ok())
        .filter(|identity| identity.len() >= EDID_BLOCK)
        .map(|identity| identity[..EDID_BLOCK].to_vec())
        .collect();
    let is_bus = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with("i2c-")
    };
    entries(DEVICES)
        .into_iter()
        .filter(is_bus)
        .filter_map(|path| Bus::open(path).ok())
        .find_map(|mut bus| {
            let identity = bus.edid().ok()?;
            identities.contains(&identity).then_some(bus)
        })
}

fn check(handle: u64) -> Result<(), NtStatus> {
    let is_known = HANDLES.lock().1.contains(&handle);
    if is_known {
        Ok(())
    } else {
        Err(INVALID_HANDLE)
    }
}

fn with_cable<T>(
    handle: u64,
    use_it: impl FnOnce(&mut Bus) -> Result<T, Error>,
) -> Result<T, NtStatus> {
    check(handle)?;
    let mut cable = cable().lock();
    let bus = cable.as_mut().ok_or(NO_DDC)?;
    let _private = Private::enter();
    use_it(bus).map_err(|error| {
        tracing::debug!("monitor did not answer: {error}");
        match error {
            Error::Unsupported { .. } => NO_SUCH_CODE,
            _ => FAILED_TO_SEND,
        }
    })
}

pub(super) fn count(_name: User<UnicodeString>, to: User<u32>) -> Reply {
    to.write(1)?;
    DONE
}

pub(super) fn open(
    _name: User<UnicodeString>,
    room: u32,
    count: User<u32>,
    to: User<u64>,
) -> Reply {
    if room == 0 {
        return Err(INVALID_PARAMETER);
    }
    let handle = new_handle();
    count.write(1)?;
    to.write(handle)?;
    DONE
}

fn new_handle() -> u64 {
    const FIRST: u64 = 0x100;
    let mut handles = HANDLES.lock();
    handles.0 += 1;
    let handle = FIRST + handles.0;
    handles.1.push(handle);
    handle
}

pub(super) fn open_target(_adapter: u64, _target: u32, to: User<u64>) -> Reply {
    to.write(new_handle())?;
    DONE
}

pub(super) fn close(handle: u64) -> Reply {
    check(handle)?;
    HANDLES.lock().1.retain(|known| *known != handle);
    DONE
}

pub(super) fn describe(handle: u64, room: u32, to: User<u16>) -> Reply {
    const NAME: &str = "Generic PnP Monitor";
    check(handle)?;
    let units: Vec<u16> = NAME.encode_utf16().chain([0]).collect();
    if (room as usize) < units.len() {
        return Err(INVALID_PARAMETER);
    }
    to.write_all(&units)?;
    DONE
}

pub(super) fn get(
    handle: u64,
    code: u8,
    kind: User<u32>,
    present: User<u32>,
    most: User<u32>,
) -> Reply {
    const SETS: u32 = 1;
    let reading = with_cable(handle, |bus| bus.read(Vcp::new(code)))?;
    if let Some(kind) = kind.given() {
        kind.write(SETS)?;
    }
    present.write(reading.current.into())?;
    if let Some(most) = most.given() {
        most.write(reading.maximum.into())?;
    }
    DONE
}

pub(super) fn set(handle: u64, code: u8, value: u32) -> Reply {
    with_cable(handle, |bus| bus.write(Vcp::new(code), value as u16))?;
    DONE
}

pub(super) fn save(handle: u64) -> Reply {
    with_cable(handle, |_| Ok(()))?;
    DONE
}

pub(super) fn timing(handle: u64, _to: User<u8>) -> Reply {
    check(handle)?;
    Err(NOT_SUPPORTED)
}

fn capabilities(handle: u64) -> Result<String, NtStatus> {
    const CODES: [u8; 12] = [
        0x02, 0x10, 0x12, 0x14, 0x16, 0x18, 0x1a, 0x60, 0x62, 0x87, 0xd6, 0xdf,
    ];
    static KNOWN: OnceLock<String> = OnceLock::new();
    if let Some(known) = KNOWN.get() {
        check(handle)?;
        return Ok(known.clone());
    }
    let answered: Vec<String> = with_cable(handle, |bus| {
        let answered = CODES
            .into_iter()
            .filter(|code| bus.read(Vcp::new(*code)).is_ok());
        Ok(answered.map(|code| format!("{code:02X}")).collect())
    })?;
    let codes = answered.join(" ");
    let text = format!("(prot(monitor)type(LCD)cmds(01 02 03)vcp({codes})mccs_ver(2.1))");
    Ok(KNOWN.get_or_init(|| text).clone())
}

pub(super) fn capabilities_len(handle: u64, to: User<u32>) -> Reply {
    to.write(capabilities(handle)?.len() as u32 + 1)?;
    DONE
}

pub(super) fn capabilities_text(handle: u64, room: u32, to: User<u8>) -> Reply {
    let mut text = capabilities(handle)?.into_bytes();
    text.push(0);
    if text.len() > room as usize {
        return Err(INVALID_PARAMETER);
    }
    to.write_all(&text)?;
    DONE
}
