use std::ops::Range;
use std::time::Duration;

use serde_json::Value;

const ACCEPTED: u16 = 202;
const UNAVAILABLE_CODES: Range<u64> = 110_000..120_000;
const UNAVAILABLE_RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Route,
    Global,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Headers {
    pub bucket: Option<String>,
    pub remaining: Option<u32>,
    pub reset_after: Option<Duration>,
    pub retry_after: Option<Duration>,
    pub scope: Scope,
}

impl Headers {
    pub fn read<'a>(header: impl Fn(&str) -> Option<&'a str>) -> Headers {
        Headers {
            bucket: header("x-ratelimit-bucket").map(str::to_owned),
            remaining: header("x-ratelimit-remaining").and_then(|value| value.parse().ok()),
            reset_after: header("x-ratelimit-reset-after").and_then(seconds),
            retry_after: header("retry-after").and_then(seconds),
            scope: match header("x-ratelimit-global") {
                Some("true") => Scope::Global,
                _ => Scope::Route,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Throttle {
    pub retry_after: Option<Duration>,
    pub scope: Scope,
}

impl Throttle {
    #[must_use]
    pub fn read(headers: &Headers, body: &[u8]) -> Throttle {
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let global = body.get("global").and_then(Value::as_bool) == Some(true);
        Throttle {
            retry_after: retry_after(&body).or(headers.retry_after),
            scope: match (headers.scope, global) {
                (Scope::Global, _) | (_, true) => Scope::Global,
                (Scope::Route, false) => Scope::Route,
            },
        }
    }
}

/// How long to wait before asking again for a resource that Discord is still preparing.
#[must_use]
pub fn unavailable(status: u16, body: &[u8]) -> Option<Duration> {
    if status != ACCEPTED {
        return None;
    }
    let body: Value = serde_json::from_slice(body).ok()?;
    let code = body.get("code").and_then(Value::as_u64)?;
    if !UNAVAILABLE_CODES.contains(&code) {
        return None;
    }
    let wait = retry_after(&body).filter(|wait| !wait.is_zero());
    Some(wait.unwrap_or(UNAVAILABLE_RETRY))
}

fn retry_after(body: &Value) -> Option<Duration> {
    duration(body.get("retry_after")?.as_f64()?)
}

fn seconds(text: &str) -> Option<Duration> {
    duration(text.parse().ok()?)
}

fn duration(seconds: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(seconds.max(0.0)).ok()
}
