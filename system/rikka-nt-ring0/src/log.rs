use core::arch::asm;
use core::fmt::{self, Write};

use rikka_nt_ring0_abi::Call;

use crate::machine;
use crate::space::physical;

const LINE_LEN: usize = 240;

pub(crate) struct Line {
    text: [u8; LINE_LEN],
    len: usize,
}

impl Line {
    pub(crate) const fn new() -> Self {
        Self {
            text: [0; LINE_LEN],
            len: 0,
        }
    }

    pub(crate) fn send(&self) {
        let mut sent = 0;
        while sent < self.len {
            let at = self.text[sent..].as_ptr() as u64;
            unsafe { asm!("/* {} */", in(reg) at, options(nostack)) };
            let Some((address, room)) = physical(at) else {
                return;
            };
            let len = (self.len - sent).min(room);
            machine::ask(Call::Print, [address, len as u64, 0, 0, 0, 0]);
            sent += len;
        }
    }
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = &mut self.text[self.len..];
        let len = text.len().min(room.len());
        room[..len].copy_from_slice(&text.as_bytes()[..len]);
        self.len += len;
        Ok(())
    }
}

#[macro_export]
macro_rules! log {
    ($($part:tt)*) => {{
        let mut line = $crate::log::Line::new();
        let _ = core::fmt::Write::write_fmt(&mut line, format_args!($($part)*));
        line.send();
    }};
}
