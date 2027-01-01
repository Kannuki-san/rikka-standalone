use serde_json::Value;

use crate::allowance::{Meter, Scope, Span, Window};

pub use crate::builder::{ResolvedSettings, Settings, endpoint, endpoint_under, key};
pub use crate::cloud_code::CloudCode;
pub use crate::completions::{Completions, CompletionsDialect, Opening, Sealing};
pub use crate::failure::{google_verification, translate};
pub use crate::headers::{Headers, headers};
pub use crate::listing::{ListedModel, lineup};
pub use crate::messages::{Messages, MessagesDialect};
pub use crate::provider::Call;
pub use crate::responses::{Responses, ResponsesDialect};
pub use crate::transport::{Authorize, Transport, client, count_of, text_of};

pub mod random {
    pub use crate::random::{bytes, uuid};
}

pub mod listing {
    pub use crate::listing::{anthropic, cloud_code, codex, lumo};
}

pub type Reader = fn(&Value) -> Vec<Window>;

#[must_use]
pub fn meter(transport: Transport, read: Reader) -> Meter {
    Meter::new(transport, read)
}

#[must_use]
pub fn posted_meter(transport: Transport, body: Value, read: Reader) -> Meter {
    Meter::posting(transport, body, read)
}

#[must_use]
pub fn window(scope: Scope, span: Span, used_percent: f64, resets_at: Option<u64>) -> Window {
    Window::used(scope, span, used_percent, resets_at)
}

/// A window whose provider tells only how many uses are left.
#[must_use]
pub fn remaining(scope: Scope, span: Span, left: u64) -> Window {
    Window::left(scope, span, left)
}

/// When an RFC 3339 time is, in seconds since the epoch.
#[must_use]
pub fn moment_of(time: &str) -> Option<u64> {
    let at: jiff::Timestamp = time.parse().ok()?;
    u64::try_from(at.as_second()).ok()
}

#[must_use]
pub fn span_of(seconds: u64) -> Span {
    Span::from_seconds(seconds)
}
