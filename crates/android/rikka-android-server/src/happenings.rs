use std::io;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::thread;

use rikka_android_binder::Binder;
use rikka_android_desktop::Event;
use rikka_android_types::{ActivityWindowInfo, Configuration, Rect, TransactionItem};

use crate::activities::{Stage, Task};
use crate::{Device, System};
use crate::activity_task_manager::schedule;

const THREAD: &str = "rikka-android-events";

/// What tells an activity that its surroundings are others.
pub(crate) fn configuration_change(
    activity: &Binder,
    task: &Task,
    configuration: &Configuration,
) -> TransactionItem {
    let bounds = Rect::of_size(task.width, task.height);
    TransactionItem::ActivityConfiguration {
        activity: activity.clone(),
        configuration: Box::new(configuration.clone()),
        window: ActivityWindowInfo {
            is_embedded: false,
            task_bounds: bounds.clone(),
            fragment_bounds: bounds,
        },
        display: 0,
    }
}

impl System {
    /// The window an app is used in, by the name other programs know it by.
    pub(crate) fn handle_of(&self, user: u32) -> Option<String> {
        let state = self.state.lock();
        let is_own = |task: &&Task| {
            let mut activities = task.activities.iter();
            activities.any(|activity| {
                activity.info.component.application.uid as u32 == user
            })
        };
        let focused = state.focused_task.and_then(|task| state.tasks.task(task));
        let own = focused
            .filter(is_own)
            .or_else(|| state.tasks.tasks.iter().rev().find(is_own))?
            .number;
        drop(state);
        self.desktop.handle(own)
    }

    /// Reacts to what happens to the windows on the desktop from now on.
    pub fn hear_desktop(self: &Arc<Self>, events: Receiver<Event>) -> io::Result<()> {
        let system = Arc::clone(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || events.into_iter().for_each(|event| system.hear(event)))
            .map(|_| ())
    }

    fn hear(self: &Arc<Self>, event: Event) {
        match event {
            Event::Resized {
                window,
                width,
                height,
            } => self.resize_task(window, width, height),
            Event::Scaled(scale) => {
                self.adapt(|device| device.density = Device::density_at(scale));
            }
            Event::Closed { window } => self.close_task(window),
            Event::Focused { window, is_focused } => self.focus_task(window, is_focused),
            Event::Input { window, input } => self.hear_input(window, input),
            Event::Composing { window, text, .. } => self.compose_text(window, &text),
            Event::Written { window, text } => self.write_text(window, &text),
            Event::Keymap(keymap) => self.follow_layout(&keymap),
            Event::Released => self.tell_completions(),
            Event::Frame { .. } => {}
        }
    }

    /// Gives all activities and windows of a task another size.
    fn resize_task(self: &Arc<Self>, number: i32, width: i32, height: i32) {
        let mut state = self.state.lock();
        let Some(task) = state.tasks.task_mut(number) else {
            return;
        };
        if (task.width, task.height) == (width, height) {
            return;
        }
        (task.width, task.height) = (width, height);
        let task = task.clone();
        let configuration = self.task_configuration(&task);
        for activity in task
            .activities
            .iter()
            .filter(|activity| activity.stage != Stage::Waiting)
        {
            let change = configuration_change(&activity.token, &task, &configuration);
            schedule(&state, activity, vec![change]);
        }
        self.resize_windows(&mut state, number);
    }

    fn close_task(self: &Arc<Self>, number: i32) {
        let top = {
            let state = self.state.lock();
            let task = state.tasks.task(number);
            task.and_then(|task| task.activities.last())
                .map(|activity| activity.token.clone())
        };
        if let Some(top) = top {
            self.finish(&top, 0, None, true);
        }
    }
}
