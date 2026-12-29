//! The folders all Android apps share, served from those of the person. Every
//! access of an app is checked by rules, as the kernel only knows users.

mod cases;
mod folders;
mod nodes;
mod protocol;
mod rules;
mod server;

pub use folders::Folders;
pub use rules::{Owner, Rules, Subject, Wish};
pub use server::{open_device, serve};
