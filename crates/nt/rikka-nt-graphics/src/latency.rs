//! Keeps what programs draw close to the input they draw it for, which NVIDIA
//! calls Reflex.
//!
//! A program that draws faster than the graphics processor fills the queue in
//! front of it, and every frame there is older by one more when it shows. So
//! where the program sleeps, before it reads its input, it is held back until
//! what it draws next reaches the graphics processor just as that gets free,
//! and with a display to wait for, just in time for that.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use rikka_nt_kernel::subsystem::{performance_counter, preferences};
use rikka_sync::{Condvar, Mutex};

use crate::gpu::Timeline;
use crate::swapchain::{Pace, refresh_rate};

type Ticks = i64;

const TICKS_PER_SECOND: Ticks = 10_000_000;
const TICKS_PER_MICROSECOND: Ticks = 10;
const NANOSECONDS_PER_TICK: u64 = 100;

const PATIENCE: Ticks = TICKS_PER_SECOND / 10;
const SPARE: Ticks = 800 * TICKS_PER_MICROSECOND;
const SPARE_OF_DISPLAY: Ticks = 1500 * TICKS_PER_MICROSECOND;

/// What a program does at a moment of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    SimulationStart,
    SimulationEnd,
    SubmissionStart,
    SubmissionEnd,
    PresentStart,
    PresentEnd,
    Input,
}

impl Step {
    const COUNT: usize = 7;
}

/// How a program wants to be held back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub has_low_latency: bool,
    /// What at least passes between two frames.
    pub interval: Duration,
}

/// What became of a frame, in microseconds of the performance counter; zero
/// where nobody knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub frame: u64,
    pub input: u64,
    pub simulation: [u64; 2],
    pub submission: [u64; 2],
    pub presentation: [u64; 2],
    /// From the present to where the graphics processor has everything.
    pub driver: [u64; 2],
    /// Between the first work handed over and its beginning.
    pub queue: [u64; 2],
    pub drawing: [u64; 2],
    /// From the end of the frame before to the end of this one.
    pub since_last: u32,
}

#[derive(Clone, Debug, Default)]
struct Frame {
    key: u64,
    number: Option<u64>,
    began: Ticks,
    steps: [Option<Ticks>; Step::COUNT],
    submitted: Option<Ticks>,
    presented: Option<Ticks>,
    handed_over: Option<Ticks>,
    drawing: Option<[Ticks; 2]>,
    since_last: Ticks,
}

#[derive(Clone, Copy, Debug, Default)]
struct Usual {
    mean: Ticks,
    deviation: Ticks,
}

impl Usual {
    fn note(&mut self, taken: Ticks) {
        const WEIGHT: Ticks = 8;
        if self.mean == 0 {
            self.mean = taken;
            return;
        }
        let off = taken - self.mean;
        self.mean += off / WEIGHT;
        self.deviation += (off.abs() - self.deviation) / WEIGHT;
    }

    fn at_most(self) -> Ticks {
        self.mean + self.deviation
    }
}

#[derive(Debug)]
struct Showing {
    pace: Arc<Pace>,
    waiting: VecDeque<(u64, Ticks)>,
    seen: (u64, Ticks),
}

#[derive(Clone, Copy, Debug)]
struct Rhythm {
    interval: Ticks,
    rate: u32,
}

impl Rhythm {
    fn interval(self) -> Ticks {
        const NEAR: Ticks = 8;
        let said = TICKS_PER_SECOND * 1000 / Ticks::from(self.rate);
        if (said - self.interval).abs() < said / NEAR {
            said
        } else {
            self.interval
        }
    }
}

impl Showing {
    fn new(pace: Arc<Pace>) -> Self {
        Self {
            seen: pace.last(),
            pace,
            waiting: VecDeque::new(),
        }
    }

    fn look(&mut self) -> Option<Ticks> {
        let (number, at) = self.pace.last();
        let (number_before, at_before) = std::mem::replace(&mut self.seen, (number, at));
        let mut handed_over = None;
        while let Some((_, then)) = self.waiting.pop_front_if(|(waiting, _)| *waiting <= number) {
            handed_over = Some(then);
        }
        let has_waited = handed_over.is_some_and(|then| then < at_before);
        (number == number_before + 1 && number_before != 0 && has_waited).then_some(at - at_before)
    }
}

#[derive(Debug, Default)]
struct Line {
    mode: Mode,
    frames: VecDeque<Frame>,
    next_key: u64,
    presenting: Option<u64>,
    drawn: Ticks,
    preparing: Usual,
    drawing: Usual,
    showing: Option<Showing>,
    rhythm: Option<Rhythm>,
    is_drawing: bool,
}

/// How many frames programs hear of.
pub const REPORT_COUNT: usize = 64;

impl Line {
    fn open(&mut self, began: Ticks, number: Option<u64>) -> &mut Frame {
        const MOST_FRAMES: usize = REPORT_COUNT * 2;
        if self.frames.len() == MOST_FRAMES {
            self.frames.pop_front();
        }
        self.next_key += 1;
        self.frames.push_back(Frame {
            key: self.next_key,
            number,
            began,
            ..Frame::default()
        });
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    fn numbered(&mut self, number: u64, now: Ticks) -> &mut Frame {
        let known = self
            .frames
            .iter()
            .rposition(|frame| frame.number == Some(number));
        let unnamed = || {
            let last = self.frames.len().checked_sub(1)?;
            self.frames[last].number.is_none().then_some(last)
        };
        match known.or_else(unnamed) {
            Some(index) => {
                let frame = &mut self.frames[index];
                frame.number = Some(number);
                frame
            }
            None => self.open(now, Some(number)),
        }
    }

    fn by_key(&mut self, key: u64) -> Option<&mut Frame> {
        self.frames.iter_mut().rfind(|frame| frame.key == key)
    }

    fn present(&mut self, now: Ticks) -> Option<u64> {
        let said = self.presenting;
        let index = match said {
            Some(number) => self
                .frames
                .iter()
                .rposition(|frame| frame.number == Some(number))?,
            None => self
                .frames
                .iter()
                .position(|frame| frame.presented.is_none())?,
        };
        if self.frames[index].presented.is_some() {
            return None;
        }
        for frame in self.frames.range_mut(..index) {
            frame.presented.get_or_insert(now);
            if frame.handed_over.is_none() {
                frame.handed_over = Some(now);
                frame.drawing = Some([now; 2]);
            }
        }
        self.is_drawing = true;
        let frame = &mut self.frames[index];
        frame.presented = Some(now);
        Some(frame.key)
    }

    fn submit(&mut self, now: Ticks) {
        let open = self
            .frames
            .iter_mut()
            .find(|frame| frame.handed_over.is_none());
        if let Some(frame) = open
            && frame.submitted.is_none()
        {
            frame.submitted = Some(now);
            let taken = now - frame.began;
            self.preparing.note(taken);
        }
    }

    fn finish(&mut self, key: u64, now: Ticks) {
        let drawn = std::mem::replace(&mut self.drawn, now);
        let Some(frame) = self.by_key(key) else {
            return;
        };
        let submitted = frame.submitted.or(frame.handed_over).unwrap_or(now);
        let start = submitted.max(drawn).min(now);
        frame.drawing = Some([start, now]);
        frame.since_last = if drawn == 0 { 0 } else { now - drawn };
        self.drawing.note(now - start);
    }

    fn look(&mut self) {
        const WEIGHT: Ticks = 4;
        let rate = refresh_rate();
        let known = self.rhythm.filter(|rhythm| rhythm.rate == rate);
        let seen = self.showing.as_mut().and_then(Showing::look);
        self.rhythm = match (known, seen) {
            (Some(Rhythm { interval, .. }), Some(seen)) => Some(Rhythm {
                interval: interval + (seen - interval) / WEIGHT,
                rate,
            }),
            (None, Some(interval)) => Some(Rhythm { interval, rate }),
            (known, None) => known,
        };
    }

    fn next_showing(&self, now: Ticks) -> Option<Ticks> {
        let showing = self.showing.as_ref()?;
        let interval = self.rhythm?.interval();
        let (shown, at) = showing.seen;
        if shown == 0 || now - at > PATIENCE {
            return None;
        }
        let last = match showing.waiting.len() {
            0 => at,
            ahead => (at + ahead as Ticks * interval).max(now),
        };
        Some(last + interval)
    }

    fn due(&self, now: Ticks) -> (Ticks, bool) {
        let last_began = self.frames.back().map(|frame| frame.began);
        let interval = Ticks::try_from(self.mode.interval.as_nanos() as u64 / NANOSECONDS_PER_TICK);
        let interval = interval.unwrap_or_default();
        let limit = last_began.map_or(now, |began| (began + interval).min(now + interval));
        if !self.mode.has_low_latency || !self.is_drawing {
            return (limit, false);
        }
        let recent = |frame: &&Frame| frame.drawing.is_none() && now - frame.began < PATIENCE;
        let mut open = self.frames.iter().rev().take(4).filter(recent);
        let ahead = self.preparing.at_most() + SPARE;
        let free = match open.next() {
            Some(_) if open.next().is_some() => return (now + PATIENCE, true),
            Some(frame) => {
                let submitted = frame.submitted.unwrap_or(now);
                submitted.max(self.drawn) + self.drawing.mean - ahead
            }
            None => now,
        };
        let shown = self.next_showing(now).map_or(now, |at| {
            at - SPARE_OF_DISPLAY - self.drawing.at_most() - ahead
        });
        (limit.max(free).max(shown), false)
    }
}

struct Latency {
    line: Mutex<Line>,
    changed: Condvar,
}

static LATENCY: LazyLock<Latency> = LazyLock::new(|| Latency {
    line: Mutex::default(),
    changed: Condvar::default(),
});

static IS_USED: AtomicBool = AtomicBool::new(false);

fn used() -> Option<&'static Latency> {
    IS_USED.load(Ordering::Relaxed).then(|| &*LATENCY)
}

fn begin_use() -> &'static Latency {
    IS_USED.store(true, Ordering::Relaxed);
    &LATENCY
}

pub fn set_mode(mode: Mode) {
    if preferences().has_reflex {
        begin_use().line.lock().mode = mode;
    }
}

/// Holds the program back until its next frame should begin.
pub fn sleep() {
    let latency = begin_use();
    let mut line = latency.line.lock();
    let entered = performance_counter();
    let mut now = entered;
    loop {
        line.look();
        let (due, is_open) = line.due(now);
        if due <= now {
            break;
        }
        if now - entered > PATIENCE && is_open {
            line.is_drawing = false;
            break;
        }
        let left = Duration::from_nanos((due - now) as u64 * NANOSECONDS_PER_TICK);
        line = latency.changed.wait_timeout(line, left).0;
        now = performance_counter();
    }
    line.open(now, None);
}

/// Notes what the program does for the frame with a number.
pub fn mark(number: u64, step: Step) {
    let now = performance_counter();
    let mut line = begin_use().line.lock();
    if step == Step::PresentStart {
        line.presenting = Some(number);
    }
    line.numbered(number, now).steps[step as usize].get_or_insert(now);
}

/// The last [`REPORT_COUNT`] frames that are drawn, the oldest first; nothing
/// until there are as many.
#[must_use]
pub fn reports() -> Vec<Report> {
    let Some(latency) = used() else {
        return Vec::new();
    };
    let line = latency.line.lock();
    let mut reports: Vec<_> = line
        .frames
        .iter()
        .rev()
        .filter_map(Frame::report)
        .take(REPORT_COUNT)
        .collect();
    if reports.len() < REPORT_COUNT {
        return Vec::new();
    }
    reports.reverse();
    reports
}

impl Frame {
    fn report(&self) -> Option<Report> {
        let time = |at: Option<Ticks>| (at.unwrap_or_default() / TICKS_PER_MICROSECOND) as u64;
        let step = |step: Step| time(self.steps[step as usize]);
        let [start, end] = self.drawing?.map(|at| time(Some(at)));
        Some(Report {
            frame: self.number?,
            input: step(Step::Input),
            simulation: [step(Step::SimulationStart), step(Step::SimulationEnd)],
            submission: [step(Step::SubmissionStart), step(Step::SubmissionEnd)],
            presentation: [step(Step::PresentStart), step(Step::PresentEnd)],
            driver: [time(self.presented), time(self.handed_over)],
            queue: [time(self.submitted.or(self.handed_over)), start],
            drawing: [start, end],
            since_last: time(Some(self.since_last)) as u32,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Presented {
    key: u64,
}

pub(crate) fn present() -> Option<Presented> {
    let key = used()?.line.lock().present(performance_counter())?;
    Some(Presented { key })
}

pub(crate) fn submit() {
    if let Some(latency) = used() {
        latency.line.lock().submit(performance_counter());
    }
}

struct Drawn {
    timeline: Arc<Timeline>,
    count: u64,
    key: u64,
}

fn watch(latency: &Latency, drawn: &Receiver<Drawn>) {
    for Drawn {
        timeline,
        count,
        key,
    } in drawn
    {
        timeline.wait(count);
        latency.line.lock().finish(key, performance_counter());
        latency.changed.notify_all();
    }
}

fn watcher() -> Option<&'static Sender<Drawn>> {
    static WATCHER: OnceLock<Option<Sender<Drawn>>> = OnceLock::new();
    let watcher = WATCHER.get_or_init(|| {
        const NAME: &str = "rikka-nt-latency";
        let (sender, drawn) = std::sync::mpsc::channel();
        let builder = std::thread::Builder::new().name(NAME.to_owned());
        rikka_nt_shared::spawn(builder, move || watch(&LATENCY, &drawn))
            .inspect_err(|error| tracing::warn!("no thread for latency: {error}"))
            .ok()?;
        Some(sender)
    });
    watcher.as_ref()
}

impl Presented {
    pub(crate) fn hand_over(self, timeline: Arc<Timeline>, count: u64) {
        let now = performance_counter();
        if let Some(frame) = LATENCY.line.lock().by_key(self.key) {
            frame.handed_over = Some(now);
        }
        if let Some(watcher) = watcher() {
            let _ = watcher.send(Drawn {
                timeline,
                count,
                key: self.key,
            });
        }
    }
}

pub(crate) fn show(pace: &Arc<Pace>, number: u64, waits: bool) {
    let Some(latency) = used() else {
        return;
    };
    let mut line = latency.line.lock();
    if !waits {
        line.showing = None;
        return;
    }
    line.look();
    let known = line.showing.take();
    let known = known.filter(|showing| Arc::ptr_eq(&showing.pace, pace));
    let showing = known.unwrap_or_else(|| Showing::new(pace.clone()));
    let showing = line.showing.insert(showing);
    showing.waiting.push_back((number, performance_counter()));
}
