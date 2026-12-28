use std::collections::VecDeque;

use futures_util::StreamExt;

use crate::error::Result;
use crate::event::Event;
use crate::stream::Stream;
use crate::transport::Events;

pub(crate) trait Assemble: Send + 'static {
    fn feed(&mut self, data: &str) -> Result<Vec<Event>>;

    fn finish(&mut self) -> Result<Vec<Event>>;
}

struct Assembling<A> {
    frames: Events,
    assembler: A,
    ready: VecDeque<Event>,
    ended: bool,
}

pub(crate) fn assemble(frames: Events, assembler: impl Assemble) -> Stream {
    let state = Assembling {
        frames,
        assembler,
        ready: VecDeque::new(),
        ended: false,
    };

    Stream::new(futures_util::stream::unfold(
        state,
        |mut state| async move {
            loop {
                if let Some(event) = state.ready.pop_front() {
                    return Some((Ok(event), state));
                }
                if state.ended {
                    return None;
                }

                let fed = match state.frames.next().await {
                    Some(frame) => frame.and_then(|frame| state.assembler.feed(frame.data())),
                    None => {
                        state.ended = true;
                        state.assembler.finish()
                    }
                };
                let events = match fed {
                    Ok(events) => events,
                    Err(error) => {
                        state.ended = true;
                        return Some((Err(error), state));
                    }
                };

                state.ready.extend(events);
            }
        },
    ))
}
