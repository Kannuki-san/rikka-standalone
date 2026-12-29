use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use rikka_android_binder::{Error, Result};
use rikka_android_interfaces::android::hardware::media::c2::frame_data::CODEC_CONFIG;
use rikka_android_interfaces::android::hardware::media::c2::status::CORRUPTED;
use rikka_android_interfaces::android::hardware::media::c2::{
    IComponentListenerProxy, Status, WorkBundle,
};
use rikka_android_types::HardwareBuffer;
use rikka_gpu::{Storing, VideoStore};
use rikka_video::{GpuStreamDecoder, StreamFrame};
use rikka_worker::{CommandReceiver, Reply};

use crate::color::{aspects, filled};
use crate::failure::not_ready;
use crate::graphics::{Graphics, Machine};
use crate::interface::Settings;
use crate::kinds::Kind;
use crate::outputs::{Outlet, Outlets, Places};
use crate::params::{CODED_COLOR, COLOR, DEFAULT_COLOR, DELAY, PICTURE_SIZE, Param};
use crate::work::{Picture, Task};

const MOST_STORING: usize = 4;
const MOST_WAITING: usize = 32;

pub(crate) enum Order {
    Decode(Vec<Task>),
    Drain,
    Flush(Reply<Vec<Task>>),
    Wake,
}

/// What a decoder is told when it starts.
pub(crate) struct Told {
    pub(crate) kind: &'static Kind,
    pub(crate) settings: Settings,
    pub(crate) listener: IComponentListenerProxy,
    pub(crate) outlets: Arc<Outlets>,
}

enum Decoded {
    Picture { task: Task, frame: Box<StreamFrame> },
    Nothing(Task),
}

struct Stored {
    storing: Storing,
    task: Task,
    picture: Picture,
    changes: Vec<Param>,
}

struct Look {
    size: [u32; 2],
    coded: [u32; 4],
    color: Param,
}

pub(crate) struct Decoding {
    told: Told,
    decoder: GpuStreamDecoder,
    store: VideoStore,
    outlet: Option<Outlet>,
    places: Places,
    _graphics: Arc<Graphics>,
    preface: Vec<u8>,
    asked: VecDeque<Task>,
    waiting: BTreeMap<i64, Task>,
    decoded: VecDeque<Decoded>,
    storing: VecDeque<Stored>,
    shown_until: i64,
    delay: u32,
    look: Option<Look>,
    is_broken: bool,
}

impl Decoding {
    pub(crate) fn new(told: Told, machine: &Machine) -> Result<Self> {
        let graphics = machine.graphics().map_err(not_ready)?;
        let decoder = GpuStreamDecoder::open(told.kind.codec, &graphics.handles);
        let delay = told.settings.get(DELAY);
        let delay = delay.and_then(|delay| delay.words.first().copied());
        Ok(Self {
            decoder: decoder.map_err(not_ready)?,
            store: VideoStore::new(&graphics.gpu).map_err(not_ready)?,
            outlet: None,
            places: Places::default(),
            _graphics: graphics,
            preface: Vec::new(),
            asked: VecDeque::new(),
            waiting: BTreeMap::new(),
            decoded: VecDeque::new(),
            storing: VecDeque::new(),
            shown_until: i64::MIN,
            delay: delay.unwrap_or(0),
            look: None,
            is_broken: false,
            told,
        })
    }

    pub(crate) fn run(mut self, orders: &CommandReceiver<Order>) {
        while !orders.is_stopped() {
            for order in orders.drain() {
                self.obey(order);
            }
            match self.advance() {
                Ok(true) => {}
                Ok(false) => {
                    if let Err(error) = self.rest(orders) {
                        tracing::error!(%error, "failed to wait for work");
                        return;
                    }
                }
                Err(error) => self.fail(&error),
            }
        }
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::Decode(_) | Order::Drain if self.is_broken => {}
            Order::Decode(tasks) => self.asked.extend(tasks),
            Order::Drain => {
                while let Some(task) = self.asked.pop_front() {
                    self.decode(task);
                }
                self.finish();
            }
            Order::Flush(reply) => {
                let tasks = self.forget();
                self.decoder.flush();
                if reply.send(tasks).is_err() {
                    tracing::debug!("nobody waits for a flush any more");
                }
            }
            Order::Wake => {}
        }
    }

    fn fail(&mut self, error: &Error) {
        self.is_broken = true;
        self.forget();
        if matches!(error, Error::Dead) {
            return;
        }
        tracing::error!(%error, component = self.told.kind.name, "failed to go on");
        let status = Status { status: CORRUPTED };
        if let Err(error) = self.told.listener.on_error(&Some(status), &CORRUPTED) {
            tracing::debug!(%error, "nobody hears of a failure");
        }
    }

    fn rest(&self, orders: &CommandReceiver<Order>) -> std::io::Result<()> {
        let outlet = match self.decoded.front() {
            Some(Decoded::Picture { .. }) => self.outlet.as_ref(),
            _ => None,
        };
        match outlet.and_then(Outlet::may_ask) {
            Some(may_ask) => orders.wait_readable(may_ask, None).map(drop),
            None => orders.wait(),
        }
    }

    /// Does what comes next. False if only others can change something.
    fn advance(&mut self) -> Result<bool> {
        let is_stored = |stored: &Stored| stored.storing.is_done();
        if self.storing.front().is_some_and(is_stored) {
            return self.deliver();
        }
        let did_something = match self.decoded.pop_front() {
            Some(Decoded::Picture { task, frame }) if self.storing.len() < MOST_STORING => {
                self.show(task, frame)?
            }
            Some(Decoded::Nothing(task)) if self.storing.is_empty() => {
                self.send(task.without_picture())?;
                true
            }
            Some(later) => {
                self.decoded.push_front(later);
                false
            }
            None => match self.asked.pop_front() {
                Some(task) => {
                    self.decode(task);
                    true
                }
                None => false,
            },
        };
        Ok(did_something || self.deliver()?)
    }

    fn deliver(&mut self) -> Result<bool> {
        let Some(stored) = self.storing.pop_front() else {
            return Ok(false);
        };
        stored.storing.wait().map_err(not_ready)?;
        let is_last = !stored.task.ends();
        let bundle = stored
            .task
            .with_picture(stored.picture, &stored.changes, is_last);
        self.send(bundle)?;
        Ok(true)
    }

    fn send(&self, bundle: WorkBundle) -> Result<()> {
        self.told.listener.on_work_done(&Some(bundle))
    }

    fn decode(&mut self, task: Task) {
        if task.flags & CODEC_CONFIG != 0 {
            if self.told.kind.is_mpeg {
                self.preface.extend(&task.data);
            }
            self.decoded.push_back(Decoded::Nothing(task));
            return;
        }
        let number = task.number();
        let last = task.ends().then(|| task.clone());
        if !task.data.is_empty() {
            let mut data = std::mem::take(&mut self.preface);
            data.extend(&task.data);
            self.waiting.insert(number, task);
            match self.decoder.decode(&data, number) {
                Ok(frames) => self.arrive(frames),
                Err(error) => {
                    tracing::warn!(%error, number, "failed to decode a picture");
                    self.give_up(number);
                }
            }
            if !self.told.kind.is_mpeg {
                self.give_up(number);
            }
            self.give_up_lost();
        } else if last.is_none() {
            self.decoded.push_back(Decoded::Nothing(task));
        }
        if let Some(last) = last {
            self.finish();
            self.decoded.push_back(Decoded::Nothing(last));
        }
    }

    fn finish(&mut self) {
        match self.decoder.finish() {
            Ok(frames) => self.arrive(frames),
            Err(error) => tracing::warn!(%error, "failed to decode the last pictures"),
        }
        let lost = std::mem::take(&mut self.waiting).into_values();
        let lost = lost.filter(|task| !task.ends()).map(Decoded::Nothing);
        self.decoded.extend(lost);
    }

    fn arrive(&mut self, frames: Vec<StreamFrame>) {
        for frame in frames {
            let Some(task) = self.waiting.remove(&frame.stamp) else {
                tracing::debug!(frame.stamp, "a picture belongs to no work");
                continue;
            };
            self.shown_until = task.ordinal.timestamp_us;
            let frame = Box::new(frame);
            self.decoded.push_back(Decoded::Picture { task, frame });
        }
    }

    fn give_up(&mut self, number: i64) {
        if let Some(task) = self.waiting.remove(&number)
            && !task.ends()
        {
            self.decoded.push_back(Decoded::Nothing(task));
        }
    }

    /// Pictures come in the order they are shown in, so those from before the
    /// last one are lost once more wait than a stream holds back.
    fn give_up_lost(&mut self) {
        if self.waiting.len() <= self.decoder.delay() as usize + 1 {
            return;
        }
        let is_late = |task: &Task| task.ordinal.timestamp_us < self.shown_until;
        let late = self.waiting.iter().filter(|(_, task)| is_late(task));
        let mut lost: Vec<_> = late.map(|(number, _)| *number).collect();
        let too_many = self.waiting.len().saturating_sub(MOST_WAITING);
        lost.extend(self.waiting.keys().take(too_many));
        for number in lost {
            self.give_up(number);
        }
    }

    /// Stores a picture where it is wanted. False if there is no room yet.
    fn show(&mut self, task: Task, frame: Box<StreamFrame>) -> Result<bool> {
        let size = [frame.width, frame.height];
        let outlet = self
            .outlet
            .get_or_insert_with(|| self.told.outlets.chosen(&self.told.settings));
        let next = self.places.next(outlet, &self.store, size, frame.is_deep)?;
        let Some(place) = next else {
            self.decoded.push_front(Decoded::Picture { task, frame });
            return Ok(false);
        };
        let (color, changes) = self.look(&frame);
        let stored = self
            .store
            .store(frame.frame, &place.memory, place.planes, size);
        let storing = match stored {
            Ok(storing) => storing,
            Err(error) => {
                self.give_back(&place.buffer);
                return Err(not_ready(error));
            }
        };
        self.storing.push_back(Stored {
            storing,
            task,
            picture: Picture {
                buffer: place.buffer,
                size,
                color,
            },
            changes,
        });
        Ok(true)
    }

    /// The colours of a picture, and what changes with it.
    fn look(&mut self, frame: &StreamFrame) -> (Param, Vec<Param>) {
        let mut changes = Vec::new();
        let delay = self.decoder.delay();
        if delay > self.delay {
            self.delay = delay;
            changes.push(Param::new(DELAY, [delay]));
        }
        let size = [frame.width, frame.height];
        let coded = aspects(frame.color);
        let color = match &self.look {
            Some(look) if look.size == size && look.coded == coded => look.color.clone(),
            _ => {
                let known = self.told.settings.get(DEFAULT_COLOR);
                let color = Param::new(COLOR, filled(coded, known.as_ref()));
                changes.push(Param::new(PICTURE_SIZE, size));
                changes.push(color.clone());
                self.look = Some(Look {
                    size,
                    coded,
                    color: color.clone(),
                });
                color
            }
        };
        if !changes.is_empty() {
            let coded = Param::new(CODED_COLOR, coded);
            self.told
                .settings
                .set(&[changes.as_slice(), &[coded]].concat());
        }
        (color, changes)
    }

    fn give_back(&self, buffer: &HardwareBuffer) {
        if let Some(outlet) = &self.outlet {
            outlet.give_back(buffer);
        }
    }

    fn forget(&mut self) -> Vec<Task> {
        let stored = std::mem::take(&mut self.storing);
        for stored in &stored {
            self.give_back(&stored.picture.buffer);
        }
        self.outlet = None;
        let stored = stored.into_iter().map(|stored| stored.task);
        let decoded = self.decoded.drain(..).map(|decoded| match decoded {
            Decoded::Picture { task, .. } | Decoded::Nothing(task) => task,
        });
        let waiting = std::mem::take(&mut self.waiting).into_values();
        self.shown_until = i64::MIN;
        self.preface.clear();
        let begun = stored.chain(decoded).chain(waiting);
        begun.chain(self.asked.drain(..)).collect()
    }
}

impl Drop for Decoding {
    fn drop(&mut self) {
        self.forget();
    }
}
