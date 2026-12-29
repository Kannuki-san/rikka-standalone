use rikka_android_binder::{Binder, Call, Object, Result, Writer, note_unanswered};

const SERVICES: &str = include_str!("../data/quiet_services.txt");

const NOTHING: usize = 4;

struct Quiet(&'static str);

impl Object for Quiet {
    fn descriptor(&self) -> &str {
        self.0
    }

    fn transact(&self, call: Call) -> Result<Writer> {
        note_unanswered(self.0, &call.code.to_string());
        let mut answer = Writer::default();
        answer.status(None);
        (0..NOTHING).for_each(|_| answer.i32(0));
        Ok(answer)
    }
}

pub(crate) fn quiet(interface: &'static str) -> Binder {
    Binder::new(Quiet(interface))
}

pub(crate) fn quiet_services() -> impl Iterator<Item = (&'static str, Binder)> {
    let services = SERVICES.lines().filter_map(|line| line.split_once(' '));
    services.map(|(name, interface)| (name, quiet(interface)))
}
