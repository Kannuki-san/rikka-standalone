//! The input method of the desktop as a text service of Windows.
//!
//! Windows runs text services inside of every program. This one takes what the
//! input method writes on the display and puts it into the text of the program,
//! which the text services framework also does for programs that only know the
//! older input method manager.

mod attribute;
mod edit;
mod library;
mod names;
mod service;

pub use library::{input_method_library, input_method_values};
