//! Where a person has their Android: the release it is made of, what its apps
//! have stored, and what the person chose for it.

mod config;
mod error;
mod google;
mod home;
mod install;
mod release;

pub use config::Config;
pub use error::{Error, Result};
pub use google::GoogleServices;
pub use home::Home;
pub use install::{Progress, Stage};
pub use release::Release;
pub use rikka_net::CancelToken;
