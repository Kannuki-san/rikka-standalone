//! Typesets LaTeX mathematics as vector pictures that sit on a line of text.

mod fallback;
mod outline;
mod typeset;

pub use typeset::{Setting, Typeset, typeset};
