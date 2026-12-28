use std::sync::Arc;

use rikka_android_types::TransactionItem;

use crate::activities::Stage;
use crate::activity_task_manager::schedule;
use crate::happenings::configuration_change;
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
        let state = self.state.lock();
        let configuration = device.configuration(device.width, device.height);
        for (_, process) in state.processes.all() {
            tell(process, &configuration);
        }
        for task in &state.tasks.tasks {
            let configuration = device.configuration(task.width, task.height);
            let shown = task.activities.iter();
            for activity in shown.filter(|activity| activity.stage != Stage::Waiting) {
                let change = configuration_change(&activity.token, task, &configuration);
                schedule(&state, activity, vec![change]);
            }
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
