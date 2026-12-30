use super::{Chart, Page, group};

pub(super) const IPC: Page = Page {
    suite: "ipc",
    title: "Messages between processes",
    about: "Rikka's session protocol against D-Bus without a broker, and against the least a \
        protocol can do: length-prefixed JSON over a Unix socket. Client and server are threads of \
        one process, and every message is a string that comes back unchanged.",
    charts: &[Chart {
        key: "messages",
        title: "Calls",
        about: "One call waits for its answer before the next is sent, except for the 32 at once.",
        groups: &[
            group("round-trip/16-bytes", "Call with 16 bytes"),
            group("round-trip/4-kib", "Call with 4 KiB"),
            group("round-trip/64-kib", "Call with 64 KiB"),
            group("pipelined/32-calls", "32 calls at once"),
            group("connect", "Connect"),
        ],
    }],
};
