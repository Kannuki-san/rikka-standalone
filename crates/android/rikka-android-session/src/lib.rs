//! The session a person's Android apps run in, as other programs reach it. The
//! first one that wants something starts it.

mod client;
mod error;
mod protocol;
mod service;

pub use client::{Adding, Session};
pub use error::{Error, Result};
pub use protocol::{App, Candidate, Choice, Permission, Purpose, Question, Request};
pub use service::Service;
