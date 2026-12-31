use std::ops::Range;
use std::time::Duration;

use discord_core::{ChannelId, Delivery, MessageId};
use rikka_app::prelude::*;

use crate::chat::Chat;
use crate::conversation::Seat;
use crate::conversation::list::items::Since;

const READ_AFTER: Duration = Duration::from_millis(800);
const FLASH_FOR: Duration = Duration::from_secs(2);
const READING: &str = "discord-read";
const FLASHING: &str = "discord-flash";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JumpTarget {
    Message(MessageId),
    Present,
}

#[derive(State)]
pub struct Reading {
    #[untracked]
    pub jump: Option<JumpTarget>,
    #[untracked]
    keep_unread_divider: bool,
    #[untracked]
    pub place: Place,
    pub since: Tracked<Option<Since>>,
    pub left_at: Tracked<Option<MessageId>>,
    pub reveal: Tracked<Option<MessageId>>,
    flash: Tracked<Option<MessageId>>,
}

impl Reading {
    pub(crate) fn new() -> Reading {
        Reading {
            jump: None,
            keep_unread_divider: false,
            place: Place::new(),
            since: Tracked::new(None),
            left_at: Tracked::new(None),
            reveal: Tracked::new(None),
            flash: Tracked::new(None),
        }
    }

    pub fn since(&self) -> Option<&Since> {
        self.since.as_ref()
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    pub fn left_at(&self) -> Option<&MessageId> {
        self.left_at.as_ref()
    }

    pub fn revealing(&self) -> Option<&MessageId> {
        self.reveal.as_ref()
    }

    pub fn flashed(&self) -> Option<&MessageId> {
        self.flash.as_ref()
    }

    pub(crate) fn read_own(&mut self) {
        self.since.set(None);
        self.keep_unread_divider = false;
    }

    pub fn reset(&mut self, since: Option<Since>) {
        self.jump = None;
        self.keep_unread_divider = false;
        self.since.set(since);
        self.left_at.set(None);
        self.reveal.set(None);
        self.flash.set(None);
    }

    pub(crate) fn request_jump(&mut self, jump: JumpTarget) {
        self.jump = Some(jump);
    }

    pub(crate) fn take_jump(&mut self) -> Option<JumpTarget> {
        self.jump.take()
    }

    pub fn reveal(&mut self, message: MessageId, flash: bool) {
        self.reveal.set(Some(message));
        if flash {
            self.flash.set(Some(message));
            after_keyed(FLASHING, FLASH_FOR, |reading: &mut Reading| {
                reading.flash.set(None);
            });
        }
    }

    pub fn revealed(&mut self) {
        if self.reveal.is_some() {
            self.reveal.set(None);
        }
    }
}

impl std::fmt::Debug for Reading {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Reading")
            .field("since", &*self.since)
            .field("left_at", &*self.left_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct Viewport {
    pub key: String,
    pub channel: ChannelId,
    pub count: usize,
    pub revealing: Option<usize>,
    pub last: Option<MessageId>,
    pub newest: bool,
}

impl Chat {
    pub fn visible_rows(&mut self, viewport: &Viewport, shown: Range<usize>) {
        skip_view();
        let location = self
            .conversation()
            .shown()
            .is_some_and(|(key, channel)| *key == viewport.key && *channel == viewport.channel);
        if !location {
            return;
        }
        let at_end = shown.end >= viewport.count;
        let reading = &mut self.conversation_mut().reading;
        match at_end {
            true => reading.left_at.set(None),
            false => {
                if reading.left_at.is_none() && viewport.newest {
                    reading.left_at.set(viewport.last);
                }
            }
        }
        if viewport.revealing.is_some_and(|at| shown.contains(&at)) {
            reading.revealed();
        }
        if at_end && viewport.newest {
            let seat = (viewport.key.clone(), viewport.channel);
            after_keyed(READING, READ_AFTER, move |chat: &mut Chat| {
                chat.read_to_end(&seat)
            });
        }
    }

    fn read_to_end(&mut self, seat: &Seat) {
        skip_view();
        let conversation = self.conversation();
        if conversation.shown() != Some(seat) || conversation.reading.keep_unread_divider {
            return;
        }
        let (key, channel) = seat;
        let Some(linked) = self.linked(key) else {
            return;
        };
        let Some(timeline) = linked
            .timeline(channel)
            .filter(|timeline| timeline.reached_newest())
        else {
            return;
        };
        let seen = timeline.last().copied();
        self.acknowledge(seat, seen);
    }

    pub(crate) fn acknowledge(&mut self, seat: &Seat, seen: Option<MessageId>) {
        let (key, channel) = seat;
        let Some(client) = self.linked(key).map(|linked| linked.client().clone()) else {
            return;
        };
        let channel = *channel;
        spawn(
            async move { client.read_to_end(&channel, seen.as_ref()).await },
            marker_moved,
        );
    }

    pub fn mark_unread(&mut self, message: &MessageId) {
        let Some((key, channel)) = self.conversation().shown().cloned() else {
            return;
        };
        let Some(linked) = self.linked(&key) else {
            return;
        };
        let (Some(timeline), Some(info)) = (linked.timeline(&channel), linked.channel(&channel))
        else {
            return;
        };
        let private = info.kind.is_private();
        let delivered: Vec<_> = timeline
            .messages()
            .iter()
            .filter(|known| known.delivery == Delivery::Delivered)
            .collect();
        let Some(at) = delivered.iter().position(|known| known.id == *message) else {
            return;
        };
        let mentions = delivered[at..]
            .iter()
            .filter(|unread| !linked.is_me(&unread.author.id))
            .filter(|unread| private || unread.mentions_me)
            .count() as u32;
        let previous = at.checked_sub(1).map(|before| delivered[before].id);
        let read = previous.unwrap_or_else(|| MessageId::new(message.get().saturating_sub(1)));
        let client = linked.client().clone();
        let reading = &mut self.conversation_mut().reading;
        reading.keep_unread_divider = true;
        reading
            .since
            .set(Some(previous.map_or(Since::Start, Since::After)));
        cancel(READING);
        spawn(
            async move { client.mark_unread(&channel, &read, mentions).await },
            marker_moved,
        );
    }
}

fn marker_moved(moved: discord_core::Result<()>) {
    if let Err(error) = moved {
        tracing::debug!("failed to move the read marker: {error}");
    }
    skip_view();
}
