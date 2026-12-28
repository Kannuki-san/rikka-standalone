use rikka_android_binder::{Binder, Call, Error, Object, Result, Writer};
use rikka_android_types::{ActivityInfo, Intent, ResultInfo};

/// Something apps hand back to say what they mean, and which answers nothing.
pub(crate) struct Token(pub(crate) &'static str);

impl Object for Token {
    fn descriptor(&self) -> &str {
        self.0
    }

    fn transact(&self, call: Call) -> Result<Writer> {
        Err(Error::UnknownTransaction(call.code))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    /// Its process is not ready for it yet.
    Waiting,
    Launched,
    Resumed,
    Paused,
    Stopped,
}

/// Who gets what an activity gives back.
#[derive(Clone, Debug)]
pub(crate) struct ResultTo {
    pub(crate) activity: Binder,
    pub(crate) who: Option<String>,
    pub(crate) request: i32,
}

/// An activity of an app, from its start until it is destroyed.
#[derive(Clone, Debug)]
pub(crate) struct Activity {
    pub(crate) token: Binder,
    pub(crate) identity: i32,
    pub(crate) task: i32,
    pub(crate) info: ActivityInfo,
    pub(crate) intent: Intent,
    /// The package that started it.
    pub(crate) caller: Option<String>,
    pub(crate) process: i32,
    pub(crate) stage: Stage,
    pub(crate) is_finishing: bool,
    pub(crate) result_to: Option<ResultTo>,
    pub(crate) results: Vec<ResultInfo>,
    pub(crate) state: Option<rikka_android_types::Bundle>,
}

impl Activity {
    pub(crate) fn package(&self) -> &str {
        let name = self.info.component.item.package_name.as_deref();
        name.unwrap_or_default()
    }
}

/// Activities on top of each other, which share a window of the desktop.
#[derive(Clone, Debug)]
pub(crate) struct Task {
    pub(crate) number: i32,
    pub(crate) affinity: Option<String>,
    pub(crate) width: i32,
    pub(crate) height: i32,
    /// From the bottom to the top.
    pub(crate) activities: Vec<Activity>,
}

/// All tasks, from the back to the front.
#[derive(Debug, Default)]
pub(crate) struct Tasks {
    pub(crate) tasks: Vec<Task>,
    last_number: i32,
}

impl Tasks {
    pub(crate) fn next_number(&mut self) -> i32 {
        self.last_number += 1;
        self.last_number
    }

    pub(crate) fn activity(&self, token: &Binder) -> Option<&Activity> {
        self.activities().find(|activity| activity.token == *token)
    }

    pub(crate) fn activity_mut(&mut self, token: &Binder) -> Option<&mut Activity> {
        let mut all = self.tasks.iter_mut().flat_map(|task| &mut task.activities);
        all.find(|activity| activity.token == *token)
    }

    pub(crate) fn activities(&self) -> impl DoubleEndedIterator<Item = &Activity> {
        self.tasks.iter().flat_map(|task| &task.activities)
    }

    pub(crate) fn task(&self, number: i32) -> Option<&Task> {
        self.tasks.iter().find(|task| task.number == number)
    }

    pub(crate) fn task_mut(&mut self, number: i32) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|task| task.number == number)
    }

    /// The activity below another one in its task.
    pub(crate) fn below(&self, token: &Binder) -> Option<&Activity> {
        let task = self.tasks.iter().find(|task| {
            task.activities
                .iter()
                .any(|activity| activity.token == *token)
        })?;
        let at = task
            .activities
            .iter()
            .position(|activity| activity.token == *token)?;
        let below = task.activities[..at].iter();
        below.rev().find(|activity| !activity.is_finishing)
    }

    /// Forgets an activity, and its task with the last one.
    pub(crate) fn remove(&mut self, token: &Binder) -> Option<Activity> {
        let index = self.tasks.iter().position(|task| {
            task.activities
                .iter()
                .any(|activity| activity.token == *token)
        })?;
        let activities = &mut self.tasks[index].activities;
        let at = activities
            .iter()
            .position(|activity| activity.token == *token)?;
        let activity = activities.remove(at);
        if activities.is_empty() {
            self.tasks.remove(index);
        }
        Some(activity)
    }
}
