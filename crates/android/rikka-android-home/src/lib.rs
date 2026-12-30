//! Where a person has their Android: the release it is made of, what its apps
//! have stored, and what the person chose for it.

mod catalogue;
mod config;
mod download;
mod error;
mod google;
mod home;
mod install;
mod microg;
mod release;

pub use config::Config;
pub use download::Downloads;
pub use error::{Error, Result};
pub use google::{Edition, GoogleServices};
pub use home::Home;
pub use install::{Progress, Stage};
pub use release::Release;
pub use rikka_net::CancelToken;
