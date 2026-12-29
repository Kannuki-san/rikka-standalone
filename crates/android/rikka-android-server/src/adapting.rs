use std::sync::Arc;

use rikka_android_types::TransactionItem;

use crate::processes::Process;
use crate::{Device, System};

const DEFAULT_DEVICE: i32 = 0;

impl System {
    /// Changes what apps know of the device, while they run.
    pub fn adapt(self: &Arc<Self>, change: impl FnOnce(&mut Device)) {
        let device = {
            let mut device = self.device.lock();
            let before = device.clone();
            change(&mut device);
            if *device == before {
                return;
            }
            device.clone()
        };
        tracing::info!(
            density = device.density,
            is_night = device.is_night,
            languages = ?device.languages,
            "device changed"
        );
        let mut state = self.state.lock();
        let configuration = device.configuration(device.width, device.height);
        for (_, process) in state.processes.all() {
            tell(process, &configuration);
        }
        let tasks: Vec<_> = state.tasks.tasks.iter().map(|task| task.number).collect();
        for task in tasks {
            self.reconfigure_shown(&mut state, task);
            let (title, _) = self.names_of(&state, task);
            self.desktop.set_title(task, &title);
        }
        drop(state);
        self.apps_changed();
    }
}

fn tell(process: &Process, configuration: &rikka_android_types::Configuration) {
    let Some(thread) = &process.thread else {
        return;
    };
    let change = TransactionItem::Configuration {
        configuration: Box::new(configuration.clone()),
        device: DEFAULT_DEVICE,
    };
    let change = rikka_android_types::ClientTransaction(vec![change]);
    if let Err(error) = thread.schedule_transaction(&Some(change)) {
        tracing::debug!(%error, "app hears no more of the device");
    }
}
