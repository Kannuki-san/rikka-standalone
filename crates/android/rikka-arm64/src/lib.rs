//! An ARM64 processor in software: runs programs for one inside a process of
//! another processor, in the same memory.

mod assembler;
mod cipher;
mod context;
mod cpu;
mod decode;
mod decode_vector;
mod emit;
mod emit_vector;
mod execute;
mod float;
mod memory;
mod op;
mod registers;
mod system;
mod trace;
mod translate;
mod translator;
mod vector;

pub use context::Context;
pub use cpu::{Cpu, Exclusive, Flags};
pub use decode::decode;
pub use execute::Flow;
pub use op::Op;
pub use system::CAPABILITIES;
pub use translate::HostState;
pub use translator::{Stop, Translator, is_supported};
