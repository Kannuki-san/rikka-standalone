use rikka_android_binder::{Binder, Call, Object, Result, Writer, note_unanswered};

/// The names of services a desktop has nothing to say to, and their interfaces.
const SERVICES: &str = include_str!("../data/quiet_services.txt");

/// A service that takes every call and answers with an empty parcel, which
/// reads as zero, false, nothing or an empty list.
struct Quiet(&'static str);

impl Object for Quiet {
    fn descriptor(&self) -> &str {
        self.0
    }

    fn transact(&self, call: Call) -> Result<Writer> {
        note_unanswered(self.0, &call.code.to_string());
        let mut answer = Writer::default();
        answer.status(None);
        Ok(answer)
    }
}

/// Something that has to be there, but that nobody needs an answer of.
pub(crate) fn quiet(interface: &'static str) -> Binder {
    Binder::new(Quiet(interface))
}

pub(crate) fn quiet_services() -> impl Iterator<Item = (&'static str, Binder)> {
    let services = SERVICES.lines().filter_map(|line| line.split_once(' '));
    services.map(|(name, interface)| (name, quiet(interface)))
}
