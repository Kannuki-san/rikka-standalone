//! Queues in shared memory between two processes, as Android's `libfmq` lays
//! them out for one that writes and one that reads.

mod bell;
mod descriptor;
mod queue;

pub use descriptor::Descriptor;
pub use queue::Queue;
