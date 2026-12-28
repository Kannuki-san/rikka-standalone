use std::fmt::Debug;

use serde_json::Value;

use crate::error::Result;

/// End-to-end encryption of a Chat Completions exchange.
pub trait Sealing: Debug + Send + Sync + 'static {
    /// Turns a plain request body into the one sent, with what opens its answer.
    fn seal(&self, body: Value) -> Result<(Value, Box<dyn Opening>)>;
}

/// Opens the streamed answer to one sealed request.
pub trait Opening: Debug + Send + 'static {
    /// The plain form of a chunk, or `None` when it carries nothing for the answer.
    fn open(&mut self, chunk: Value) -> Result<Option<Value>>;

    /// The chunk withheld until the answer was whole, if any.
    fn close(&mut self) -> Result<Option<Value>>;
}
