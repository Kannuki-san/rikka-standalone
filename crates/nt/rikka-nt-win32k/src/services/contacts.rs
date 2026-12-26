use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, process_id, set_last_error};
use rikka_nt_measures::contact::himetric;
use rikka_sync::Mutex;

use super::{session, window};
use crate::contacts::{
    self, Frame, MOST_FINGERS, MOUSE_POINTER, SCREEN_DEVICE, Sample, Senseless, Source, Tool,
    ToolInfo, Touch,
};
use crate::geometry::Rect;
use crate::messages::post;
use crate::raw::MOUSE_HANDLE;
use crate::session::Session;
use crate::threads;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_FLAGS: u32 = 1004;
const ERROR_INVALID_ADDRESS: u32 = 487;

const MOST_CONTACTS: u32 = 256;
const MOUSE: u32 = 4;

fn fail(error: u32) -> bool {
    set_last_error(error);
    false
}

fn done(result: Result<(), rikka_nt_abi::NtStatus>) -> bool {
    match result {
        Ok(()) => true,
        Err(_) => fail(ERROR_INVALID_ADDRESS),
    }
}

static INJECTOR: AtomicU64 = AtomicU64::new(0);

pub(super) fn begin_injection(most: u32, feedback: u32) -> bool {
    let is_sensible = (1..=MOST_CONTACTS).contains(&most) && (1..=3).contains(&feedback);
    let Some(session) = session().filter(|_| is_sensible) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    let process = process_id();
    let device = session.contacts.add_player(process, Tool::Touch, most);
    let before = INJECTOR.swap(device, Ordering::Relaxed);
    session.contacts.remove_player(session, process, before);
    true
}

fn play(session: &Session, device: u64, infos: Result<Vec<ToolInfo>, u32>) -> bool {
    let Some((tool, most)) = session.contacts.player(process_id(), device) else {
        return fail(ERROR_INVALID_HANDLE);
    };
    let infos = match infos {
        Ok(infos) if (1..=most as usize).contains(&infos.len()) => infos,
        Ok(_) => return fail(ERROR_INVALID_PARAMETER),
        Err(error) => return fail(error),
    };
    if infos.iter().any(|info| info.pointer.kind != tool as u32) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let samples: Vec<Sample> = infos
        .iter()
        .map(|info| Sample {
            identifier: info.pointer.identifier,
            flags: info.pointer.flags,
            point: info.pointer.point,
            details: info.details,
        })
        .collect();
    let source = Source::Program(device);
    match session.contacts.follow(session, source, tool, &samples) {
        Ok(()) => true,
        Err(Senseless) => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn inject_touches(count: u32, infos: User<ToolInfo>) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let device = INJECTOR.load(Ordering::Relaxed);
    if device == 0 || count == 0 || count > MOST_CONTACTS {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let infos = infos.read_all(count as usize);
    play(session, device, infos.map_err(|_| ERROR_INVALID_ADDRESS))
}

pub(super) fn create_device(request: User<[u32; 3]>, to: User<u64>) -> bool {
    let (Some(session), Ok([kind, most, feedback])) = (session(), request.read()) else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    let tool = Tool::of(kind);
    let is_sensible = match tool {
        Some(Tool::Pen) => most == 1,
        _ => (1..=MOST_CONTACTS).contains(&most),
    };
    let Some(tool) = tool.filter(|_| is_sensible && (1..=3).contains(&feedback)) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    let device = session.contacts.add_player(process_id(), tool, most);
    done(to.write(device))
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct KindInfo {
    kind: u32,
    padding: u32,
    info: ToolInfo,
}

unsafe impl Plain for KindInfo {}

pub(super) fn inject_pointers(device: u64, infos: User<KindInfo>, count: u32) -> bool {
    let Some(session) = session() else {
        return false;
    };
    if count == 0 || count > MOST_CONTACTS {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let infos = infos.read_all(count as usize).map(|infos| {
        let own = infos.into_iter().map(|given| {
            let mut info = given.info;
            info.pointer.kind = given.kind;
            info
        });
        own.collect()
    });
    play(session, device, infos.map_err(|_| ERROR_INVALID_ADDRESS))
}

pub(super) fn remove_device(device: u64) -> bool {
    let is_done = session().is_some_and(|session| {
        session
            .contacts
            .remove_player(session, process_id(), device)
    });
    is_done || fail(ERROR_INVALID_HANDLE)
}

fn with_frames<T>(
    pointer: u32,
    use_it: impl FnOnce(&mut dyn ExactSizeIterator<Item = &Frame>) -> T,
) -> Option<T> {
    let thread = threads::current(session()?).ok()?;
    let heard = thread.heard.lock();
    let frames = heard.frames(pointer)?;
    Some(use_it(&mut frames.iter().map(|frame| &**frame)))
}

fn info_of(frame: &Frame, pointer: u32) -> Option<ToolInfo> {
    let mut pointers = frame.pointers.iter();
    pointers
        .find(|info| info.pointer.identifier == pointer)
        .copied()
}

fn latest(pointer: u32) -> Option<ToolInfo> {
    with_frames(pointer, |frames| info_of(frames.next()?, pointer)).flatten()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn information(
    pointer: u32,
    kind: u32,
    has_history: bool,
    is_of_frame: bool,
    len: u32,
    entries: User<u32>,
    pointers: User<u32>,
    to: User<u8>,
) -> bool {
    const ANY: u32 = 1;
    const POINTER_LEN: usize = size_of::<crate::contacts::PointerInfo>();
    const PEN_LEN: usize = POINTER_LEN + 24;
    let wanted_len = match Tool::of(kind) {
        None if kind == ANY => POINTER_LEN,
        Some(Tool::Touch) => size_of::<ToolInfo>(),
        Some(Tool::Pen) => PEN_LEN,
        None => return fail(ERROR_INVALID_PARAMETER),
    };
    if len as usize != wanted_len {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let rows = with_frames(pointer, |frames| {
        let count = frames.len() as u32;
        let rows = frames.enumerate().map(|(index, frame)| {
            let is_wanted = |info: &&ToolInfo| {
                let is_same_kind = kind == ANY || info.pointer.kind == kind;
                is_same_kind && (is_of_frame || info.pointer.identifier == pointer)
            };
            let row = frame.pointers.iter().filter(is_wanted);
            row.map(|info| {
                let mut info = *info;
                info.pointer.history = count - index as u32;
                info
            })
            .collect::<Vec<_>>()
        });
        rows.collect::<Vec<_>>()
    });
    let Some(mut rows) = rows.filter(|rows| rows.first().is_some_and(|row| !row.is_empty())) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    if !has_history {
        rows.truncate(1);
    }
    let width = rows[0].len();
    rows.retain(|row| row.len() == width);
    let (Ok(entry_room), Ok(pointer_room)) = (entries.read(), pointers.read()) else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    let counts = entries
        .write(rows.len() as u32)
        .and_then(|()| pointers.write(width as u32));
    if counts.is_err() {
        return fail(ERROR_INVALID_ADDRESS);
    }
    if to.address() == 0 {
        return true;
    }
    if (pointer_room as usize) < width {
        return fail(ERROR_INSUFFICIENT_BUFFER);
    }
    let shown = rows.into_iter().take(entry_room as usize).flatten();
    for (index, info) in shown.enumerate() {
        let bytes = crate::messages::bytes_of(&info);
        let at = to.byte_offset(index * wanted_len);
        if at.write_all(&bytes[..wanted_len]).is_err() {
            return fail(ERROR_INVALID_ADDRESS);
        }
    }
    true
}

pub(super) fn kind(pointer: u32, to: User<u32>) -> bool {
    let kind = match pointer {
        MOUSE_POINTER => Some(MOUSE),
        pointer => latest(pointer).map(|info| info.pointer.kind),
    };
    match kind {
        Some(kind) => done(to.write(kind)),
        None => fail(ERROR_INVALID_PARAMETER),
    }
}

const FIRST_CURSOR: u32 = 2;

pub(super) fn cursor(pointer: u32, to: User<u32>) -> bool {
    match (pointer, latest(pointer)) {
        (MOUSE_POINTER, _) => done(to.write(MOUSE_POINTER)),
        (_, Some(_)) => done(to.write(FIRST_CURSOR)),
        _ => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn transform(pointer: u32, count: u32, to: User<[f32; 16]>) -> bool {
    let known = with_frames(pointer, |frames| frames.len());
    if known.is_none_or(|known| count == 0 || count as usize > known) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut same = [0.0; 16];
    for index in 0..4 {
        same[index * 5] = 1.0;
    }
    done(to.write_all(&vec![same; count as usize]))
}

pub(super) fn frame_times(pointer: u32, count: User<u32>, to: User<u64>) -> bool {
    let times = with_frames(pointer, |frames| {
        let infos = frames.filter_map(|frame| info_of(frame, pointer));
        infos.map(|info| info.pointer.counter).collect::<Vec<_>>()
    });
    let (Some(times), Ok(room)) = (times, count.read()) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    if count.write(times.len() as u32).is_err() {
        return fail(ERROR_INVALID_ADDRESS);
    }
    let shown = times.len().min(room as usize);
    to.address() == 0 || done(to.write_all(&times[..shown]))
}

pub(super) fn skip_frame(pointer: u32) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let frame = latest(pointer).map(|info| info.pointer.frame);
    let (Some(frame), Ok(thread)) = (frame, threads::current(session)) else {
        return fail(ERROR_ACCESS_DENIED);
    };
    thread.queue.skip_frame(frame);
    true
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct DeviceInfo {
    orientation: u32,
    padding: u32,
    device: u64,
    kind: u32,
    more_padding: u32,
    monitor: u64,
    first_cursor: u32,
    most: u16,
    name: [u16; 520],
    last_padding: u16,
}

unsafe impl Plain for DeviceInfo {}

const EXTERNAL_PEN: u32 = 2;
const TOUCH_SCREEN: u32 = 3;

fn device_of(session: &Session, device: u64) -> Option<(Tool, u16)> {
    if device == SCREEN_DEVICE && session.contacts.has_screen() {
        return Some((Tool::Touch, MOST_FINGERS));
    }
    let (tool, most) = session.contacts.any_player(device)?;
    Some((tool, most as u16))
}

fn describe(session: &Session, device: u64) -> Option<DeviceInfo> {
    const NAME: &str = "Touch screen";
    let (tool, most) = device_of(session, device)?;
    let mut name = [0; 520];
    for (unit, letter) in name.iter_mut().zip(NAME.encode_utf16()) {
        *unit = letter;
    }
    Some(DeviceInfo {
        orientation: 0,
        padding: 0,
        device,
        kind: match tool {
            Tool::Touch => TOUCH_SCREEN,
            Tool::Pen => EXTERNAL_PEN,
        },
        more_padding: 0,
        monitor: session.monitor().into(),
        first_cursor: FIRST_CURSOR,
        most,
        name,
        last_padding: 0,
    })
}

pub(super) fn devices(count: User<u32>, to: User<DeviceInfo>) -> bool {
    let (Some(session), Ok(room)) = (session(), count.read()) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    let known = describe(session, SCREEN_DEVICE);
    if count.write(known.is_some().into()).is_err() {
        return fail(ERROR_INVALID_ADDRESS);
    }
    match known {
        Some(_) if to.address() == 0 => true,
        Some(_) if room == 0 => fail(ERROR_INSUFFICIENT_BUFFER),
        Some(known) => done(to.write(known)),
        None => true,
    }
}

pub(super) fn device(device: u64, to: User<DeviceInfo>) -> bool {
    let known = session().and_then(|session| describe(session, device));
    known.map_or_else(
        || fail(ERROR_INVALID_PARAMETER),
        |known| done(to.write(known)),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(super) struct Property {
    logical: [i32; 2],
    physical: [i32; 2],
    unit: u32,
    exponent: u32,
    page: u16,
    usage: u16,
}

unsafe impl Plain for Property {}

fn properties(session: &Session) -> [Property; 2] {
    const DESKTOP_PAGE: u16 = 1;
    const ACROSS: u16 = 0x30;
    const DOWN: u16 = 0x31;
    const CENTIMETERS: u32 = 0x11;
    const THOUSANDTHS: u32 = 0x0d;
    let screen = session.screen();
    let dots = session.dots().0.into();
    let property = |len: i32, usage: u16| Property {
        logical: [0, len - 1],
        physical: [0, himetric(len, dots)],
        unit: CENTIMETERS,
        exponent: THOUSANDTHS,
        page: DESKTOP_PAGE,
        usage,
    };
    [
        property(screen.width(), ACROSS),
        property(screen.height(), DOWN),
    ]
}

fn give_list<T: Plain>(list: &[T], count: User<u32>, to: User<T>) -> bool {
    let Ok(room) = count.read() else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    if count.write(list.len() as u32).is_err() {
        return fail(ERROR_INVALID_ADDRESS);
    }
    if to.address() == 0 {
        return true;
    }
    if (room as usize) < list.len() {
        return fail(ERROR_INSUFFICIENT_BUFFER);
    }
    done(to.write_all(list))
}

pub(super) fn device_properties(device: u64, count: User<u32>, to: User<Property>) -> bool {
    match session().filter(|session| device_of(session, device).is_some()) {
        Some(session) => give_list(&properties(session), count, to),
        None => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn device_cursors(device: u64, count: User<u32>, to: User<[u32; 2]>) -> bool {
    const TIP: u32 = 1;
    match session().filter(|session| device_of(session, device).is_some()) {
        Some(_) => give_list(&[[FIRST_CURSOR, TIP]], count, to),
        None => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn device_rects(device: u64, own: User<Rect>, screen: User<Rect>) -> bool {
    let is_known =
        |session: &&Session| device == MOUSE_HANDLE || device_of(session, device).is_some();
    let Some(session) = session().filter(is_known) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    let whole = session.screen();
    done(
        own.write(measured(session, whole))
            .and_then(|()| screen.write(whole)),
    )
}

fn measured(session: &Session, area: Rect) -> Rect {
    let dots = session.dots().0.into();
    let [left, top, right, bottom] =
        [area.left, area.top, area.right, area.bottom].map(|side| himetric(side, dots));
    Rect::new(left, top, right, bottom)
}

pub(super) fn physical_rect(device: u64, to: User<Rect>) -> bool {
    match session().filter(|session| device_of(session, device).is_some()) {
        Some(session) => done(to.write(measured(session, session.screen()))),
        None => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn device_orientation(device: u64, to: User<u32>) -> bool {
    match session().filter(|session| device_of(session, device).is_some()) {
        Some(_) => done(to.write(0)),
        None => fail(ERROR_INVALID_HANDLE),
    }
}

pub(super) fn device_space(device: u64, to: User<[u32; 2]>) -> bool {
    match session().filter(|session| device_of(session, device).is_some()) {
        Some(_) => done(to.write([0; 2])),
        None => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn measure_at(
    device: u64,
    _x: i32,
    _y: i32,
    across: User<f32>,
    down: User<f32>,
) -> bool {
    const PER_INCH: f32 = 2540.0;
    match session().filter(|session| device_of(session, device).is_some()) {
        Some(session) => {
            let scale = PER_INCH / f32::from(session.dots().0);
            done(across.write(scale).and_then(|()| down.write(scale)))
        }
        None => fail(ERROR_INVALID_PARAMETER),
    }
}

pub(super) fn raw_data(
    pointer: u32,
    history: u32,
    count: u32,
    wanted: User<Property>,
    to: User<i32>,
) -> bool {
    const MOST: u32 = 16;
    let Some(session) = session().filter(|_| (1..=MOST).contains(&count)) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    let known = properties(session);
    let Ok(wanted) = wanted.read_all(count as usize) else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    let places: Option<Vec<usize>> = wanted
        .iter()
        .map(|wanted| {
            let mut known = known.iter();
            known.position(|known| (known.page, known.usage) == (wanted.page, wanted.usage))
        })
        .collect();
    let points = with_frames(pointer, |frames| {
        let infos = frames.filter_map(|frame| info_of(frame, pointer));
        infos
            .map(|info| [info.pointer.point.x, info.pointer.point.y])
            .collect::<Vec<_>>()
    });
    let (Some(places), Some(points)) = (places, points) else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    if history == 0 || history as usize > points.len() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let points = &points[..history as usize];
    let values: Vec<i32> = points
        .iter()
        .flat_map(|point| places.iter().map(|place| point[*place]))
        .collect();
    done(to.write_all(&values))
}

pub(super) fn want_touch(handle: u64, marks: u32, wants: bool) -> bool {
    const KNOWN_MARKS: u32 = 3;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    if marks & !KNOWN_MARKS != 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut windows = session.windows.lock();
    match windows.get_mut(handle) {
        Some(window) if window.process == process_id() => {
            window.touch = wants.then_some(marks);
            true
        }
        _ => {
            drop(windows);
            fail(ERROR_ACCESS_DENIED)
        }
    }
}

pub(super) fn wants_touch(handle: u64, to: User<u32>) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    let marks = {
        let windows = session.windows.lock();
        windows.get(handle).and_then(|window| window.touch)
    };
    if to.address() != 0 && to.write(marks.unwrap_or_default()).is_err() {
        return fail(ERROR_INVALID_ADDRESS);
    }
    marks.is_some()
}

pub(super) fn touches(handle: u64, count: u32, to: User<Touch>, len: u32) -> bool {
    if len as usize != size_of::<Touch>() || count == 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let thread = session().and_then(|session| threads::current(session).ok());
    let touches = thread.and_then(|thread| thread.heard.lock().touches(handle).map(<[_]>::to_vec));
    match touches {
        Some(touches) => {
            let shown = touches.len().min(count as usize);
            done(to.write_all(&touches[..shown]))
        }
        None => fail(ERROR_INVALID_HANDLE),
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Gesture {
    len: u32,
    flags: u32,
    identifier: u32,
    padding: u32,
    window: u64,
    point: [i16; 2],
    instance: u32,
    sequence: u32,
    more_padding: u32,
    arguments: u64,
    extra_len: u32,
    last_padding: u32,
}

unsafe impl Plain for Gesture {}

type Gestures = HashMap<u64, (Gesture, Vec<u8>)>;

static GESTURES: Mutex<Option<Gestures>> = Mutex::new(None);

pub(super) fn tell_gesture(
    handle: u64,
    reserved: u64,
    gesture: User<Gesture>,
    flags: u32,
    extra: User<u8>,
) -> bool {
    const WM_GESTURE: u32 = 0x0119;
    const MOST_EXTRA: usize = 0x1000;
    const MOST_KEPT: usize = 256;
    static LAST: AtomicU64 = AtomicU64::new(0);
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    let Ok(gesture) = gesture.read() else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    let extra_len = gesture.extra_len as usize;
    let is_sensible = reserved == 0
        && flags == 0
        && gesture.len as usize == size_of::<Gesture>()
        && extra_len <= MOST_EXTRA
        && (extra_len == 0) == (extra.address() == 0);
    if !is_sensible {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let Ok(extra) = extra.read_all(extra_len) else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    let number = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let mut gestures = GESTURES.lock();
        let gestures = gestures.get_or_insert_default();
        if gestures.len() >= MOST_KEPT {
            gestures.clear();
        }
        gestures.insert(number, (gesture, extra));
    }
    post(
        session,
        handle,
        WM_GESTURE,
        gesture.identifier.into(),
        number,
    )
}

pub(super) fn gesture(handle: u64, to: User<Gesture>) -> bool {
    let known = {
        let mut gestures = GESTURES.lock();
        let gestures = gestures.get_or_insert_default();
        let known = gestures.get(&handle).map(|(gesture, _)| *gesture);
        if known.is_some_and(|gesture| gesture.extra_len == 0) {
            gestures.remove(&handle);
        }
        known
    };
    match known {
        Some(gesture) => done(to.write(gesture)),
        None => fail(ERROR_INVALID_HANDLE),
    }
}

pub(super) fn gesture_extra(handle: u64, len: u32, to: User<u8>) -> bool {
    let known = {
        let gestures = GESTURES.lock();
        let known = gestures.as_ref().and_then(|known| known.get(&handle));
        known.map(|(_, extra)| extra.clone())
    };
    match known {
        Some(extra) if extra.len() > len as usize => fail(ERROR_INSUFFICIENT_BUFFER),
        Some(extra) => done(to.write_all(&extra)),
        None => fail(ERROR_INVALID_HANDLE),
    }
}

type Setting = [u32; 3];

const MOST_SETTINGS: u32 = 256;

pub(super) fn set_gestures(
    handle: u64,
    reserved: u32,
    count: u32,
    settings: User<Setting>,
    len: u32,
) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    let is_sensible = reserved == 0
        && len as usize == size_of::<Setting>()
        && (1..MOST_SETTINGS).contains(&count);
    if !is_sensible {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let Ok(settings) = settings.read_all(count as usize) else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    if settings.iter().any(|[_, want, block]| want & block != 0) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut windows = session.windows.lock();
    let Some(window) = windows.get_mut(handle) else {
        return false;
    };
    for [identifier, want, block] in settings {
        let mut known = window.gestures.iter_mut();
        match known.find(|[known, ..]| *known == identifier) {
            Some(known) => {
                known[1] = known[1] & !block | want;
                known[2] = known[2] & !want | block;
            }
            None => window.gestures.push([identifier, want, block]),
        }
    }
    true
}

pub(super) fn gestures(
    handle: u64,
    reserved: u32,
    flags: u32,
    count: User<u32>,
    to: User<Setting>,
    len: u32,
) -> bool {
    const INCLUDES_PARENTS: u32 = 1;
    let Some(session) = session() else {
        return false;
    };
    let Some(handle) = window(session, handle) else {
        return false;
    };
    if reserved != 0 || len as usize != size_of::<Setting>() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    if flags & !INCLUDES_PARENTS != 0 {
        return fail(ERROR_INVALID_FLAGS);
    }
    let Ok(room) = count.read() else {
        return fail(ERROR_INVALID_ADDRESS);
    };
    if !(1..MOST_SETTINGS).contains(&room) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let settings = {
        let windows = session.windows.lock();
        let mut found: Vec<Setting> = Vec::new();
        let mut at = windows.get(handle);
        while let Some(window) = at {
            for setting in &window.gestures {
                if found.iter().all(|known| known[0] != setting[0]) {
                    found.push(*setting);
                }
            }
            at = (flags & INCLUDES_PARENTS != 0)
                .then(|| windows.get(window.parent))
                .flatten();
        }
        found
    };
    let shown = settings.len().min(room as usize);
    done(count.write(shown as u32)) && done(to.write_all(&settings[..shown]))
}

pub(super) fn follow_devices(handle: u64, _hears_range: bool) -> bool {
    session().is_some_and(|session| window(session, handle).is_some())
}

pub(super) fn set_mouse_as_pointer(is_wanted: bool) -> bool {
    contacts::decide_mouse(is_wanted) || fail(ERROR_ACCESS_DENIED)
}

pub(super) fn is_mouse_pointer() -> bool {
    contacts::is_mouse_pointer()
}

pub(super) fn promote(pointer: u32, kind: u32) -> bool {
    let is_done = session().is_some_and(|session| {
        let thread = threads::current(session);
        thread.is_ok_and(|thread| contacts::promote(session, &thread, pointer & 0xffff, kind))
    });
    is_done || fail(ERROR_INVALID_PARAMETER)
}

pub(super) fn set_mouse_as_pointer_of_thread() -> bool {
    contacts::choose_for_thread();
    true
}

pub(super) fn set_mouse_as_pointer_of_window(handle: u64, is_wanted: bool) -> bool {
    let own = session().and_then(|session| {
        let handle = window(session, handle)?;
        let windows = session.windows.lock();
        let window = windows.get(handle)?;
        (window.process == process_id()).then_some(handle)
    });
    match own {
        Some(window) => {
            contacts::choose_for_window(window, is_wanted);
            true
        }
        None => fail(ERROR_ACCESS_DENIED),
    }
}

pub(super) fn set_promotion(_is_wanted: bool) -> bool {
    contacts::is_mouse_pointer() || fail(ERROR_ACCESS_DENIED)
}

pub(super) fn hide_visualization(pointer: u32) -> bool {
    pointer > MOUSE_POINTER && pointer <= 0xffff || fail(ERROR_INVALID_PARAMETER)
}
