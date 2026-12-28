use std::os::fd::OwnedFd;
use std::sync::OnceLock;

use rikka_android_binder::{Binder, Call, Error, Object, Result, Writer};
use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};

const GET_SENSORS: u32 = 1;
const CONNECT: u32 = 2;
const GET_DYNAMIC_SENSORS: u32 = 4;
const CONNECT_DIRECTLY: u32 = 5;
const GET_RUNTIME_SENSORS: u32 = 7;
const LISTEN: u32 = 10;
const DONE: i32 = 0;

pub(crate) struct Sensors;

impl Object for Sensors {
    fn descriptor(&self) -> &str {
        "android.gui.SensorServer"
    }

    fn transact(&self, mut call: Call) -> Result<Writer> {
        call.data.interface()?;
        let mut answer = Writer::new();
        match call.code {
            GET_SENSORS | GET_DYNAMIC_SENSORS | GET_RUNTIME_SENSORS => answer.u32(0),
            CONNECT => answer.binder(Some(&Binder::new(NoEvents::default()))),
            CONNECT_DIRECTLY => answer.binder(None),
            GET_SENSORS..=LISTEN => answer.i32(DONE),
            code => return Err(Error::UnknownTransaction(code)),
        }
        Ok(answer)
    }
}

const GET_CHANNEL: u32 = 1;
const DESTROY: u32 = 6;

#[derive(Default)]
struct NoEvents(OnceLock<(OwnedFd, OwnedFd)>);

impl Object for NoEvents {
    fn descriptor(&self) -> &str {
        "android.gui.SensorEventConnection"
    }

    fn transact(&self, mut call: Call) -> Result<Writer> {
        call.data.interface()?;
        let mut answer = Writer::new();
        match call.code {
            GET_CHANNEL => {
                if self.0.get().is_none() {
                    let kind = SocketType::SEQPACKET;
                    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
                    let ends = socketpair(AddressFamily::UNIX, kind, flags, None);
                    let _ = self.0.set(ends.map_err(std::io::Error::from)?);
                }
                if let Some((receiver, _)) = self.0.get() {
                    answer.file(receiver);
                }
            }
            GET_CHANNEL..=DESTROY => answer.i32(DONE),
            code => return Err(Error::UnknownTransaction(code)),
        }
        Ok(answer)
    }
}
