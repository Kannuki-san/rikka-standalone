use futures_util::StreamExt;
use serde_json::Value;

use crate::cloud_code::CloudCode;
use crate::cloud_code::decode::{self, CONTINUATION_TOKEN, Finish};
use crate::error::Error;
use crate::request::Request;
use crate::transport::Events;

const MOST_LEGS: usize = 32;

struct Legs {
    cloud: CloudCode,
    request: Request,
    frames: Events,
    continuation: Option<String>,
    opened: usize,
}

pub(super) fn followed(cloud: CloudCode, request: Request, first: Events) -> Events {
    let legs = Legs {
        cloud,
        request,
        frames: first,
        continuation: None,
        opened: 1,
    };

    Box::pin(futures_util::stream::unfold(legs, |mut legs| async move {
        loop {
            if let Some(frame) = legs.frames.next().await {
                if let Ok(frame) = &frame
                    && let Some(token) = continuation(frame.data())
                {
                    legs.continuation = Some(token);
                }
                return Some((frame, legs));
            }

            let token = legs.continuation.take()?;
            if legs.opened == MOST_LEGS {
                let endless = Error::Malformed("the answer never came to an end".to_owned());
                return Some((Err(endless), legs));
            }
            legs.opened += 1;
            match legs.cloud.leg(&legs.request, Some(&token)).await {
                Ok(frames) => legs.frames = frames,
                Err(error) => return Some((Err(error), legs)),
            }
        }
    }))
}

fn continuation(data: &str) -> Option<String> {
    if !data.contains(CONTINUATION_TOKEN) {
        return None;
    }
    let frame: Value = serde_json::from_str(data).ok()?;
    match decode::finish(decode::candidate(decode::answer(&frame))?)? {
        Finish::Continued { token } => Some(token.to_owned()),
        Finish::Ended { .. } => None,
    }
}
