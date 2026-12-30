use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Exception, Reader, Result, Writer};
use rikka_android_interfaces::android::app::{
    IActivityClientController, IActivityClientControllerServer, IActivityTaskManager,
    IApplicationThreadProxy,
};
use rikka_android_types::{
    ActivityInfo, ActivityLaunch, ActivityWindowInfo, Bundle, ClientTransaction, ComponentName,
    Configuration, Intent, Point, ProfilerInfo, Rect, ResultInfo, SizeBuckets, TransactionItem,
};

use crate::account_choices::AccountWish;
use crate::activities::{Activity, ResultTo, Stage, Task, Token};
use crate::errands::{Errand, is_for_settings};
use crate::packages::ANY_USER_GRANT;
use crate::pending_intents::{self, Firing};
use crate::pickers::{chooser_target, desktop_choices, finding};
use crate::questions::{REQUEST_PERMISSIONS, RESULT_CANCELED, special_permission};
use crate::sizes::keeps_size;
use crate::system::State;
use crate::windows::{BASE_WINDOW, MATCH_PARENT};
use crate::{Error, System};

const STARTED: i32 = 0;
const NOT_FOUND: i32 = -92;
const PERMISSION_DENIED: i32 = -94;
const TOP: i32 = 2;
const CANCELED: i32 = 0;
pub(crate) const NEW_TASK: i32 = 0x1000_0000;
const CLEAR_TASK: i32 = 0x8000;
const CLEAR_TOP: i32 = 0x0400_0000;
const SINGLE_TOP: i32 = 0x2000_0000;
const LAUNCH_SINGLE_TOP: i32 = 1;
const LAUNCH_SINGLE_TASK: i32 = 2;
const LAUNCH_SINGLE_INSTANCE: i32 = 3;
const FINISH_TASK_WITH_ACTIVITY: i32 = 2;
const LANDSCAPE: [i32; 4] = [0, 6, 8, 11];
const PORTRAIT: [i32; 4] = [1, 7, 9, 12];

pub(crate) struct Beginning {
    pub(crate) intent: Intent,
    pub(crate) mime_type: Option<String>,
    pub(crate) caller: Option<Caller>,
    pub(crate) result_to: Option<ResultTo>,
}

impl System {
    pub(crate) fn start_activity(self: &Arc<Self>, beginning: Beginning) -> Result<i32, Error> {
        let Beginning {
            mut intent,
            mime_type,
            caller,
            result_to,
        } = beginning;
        if intent.action.as_deref() == Some(REQUEST_PERMISSIONS)
            && let (Some(caller), Some(to)) = (caller, &result_to)
        {
            self.request_permissions(&intent, caller, to.clone());
            return Ok(STARTED);
        }
        if let (Some(permission), Some(caller)) = (special_permission(&intent), caller) {
            self.ask_for_special(permission, caller, result_to);
            return Ok(STARTED);
        }
        if let (Some(wish), Some(caller)) = (AccountWish::of(&intent), caller) {
            self.choose_account(wish, caller, result_to);
            return Ok(STARTED);
        }
        let target = chooser_target(&intent);
        let finding = finding(target.as_ref().unwrap_or(&intent));
        if let (Some(finding), Some(caller)) = (finding, caller) {
            self.find_for(finding, caller, result_to);
            return Ok(STARTED);
        }
        if let Some(target) = target {
            let beginning = Beginning {
                intent: target,
                mime_type: None,
                caller,
                result_to,
            };
            self.choose_for(beginning, Vec::new());
            return Ok(STARTED);
        }
        let mime_type = mime_type.or_else(|| intent.mime_type.clone());
        if let (Some(errand), Some(caller)) = (Errand::of(&intent, mime_type.as_deref()), caller) {
            self.run_errand(errand, caller, result_to);
            return Ok(STARTED);
        }
        let mut found = self.activities_for(&intent, mime_type.as_deref());
        if let Some(address) = self.address_for_desk(&intent, found.first()) {
            self.desk.open(address).map_err(Error::Store)?;
            return Ok(STARTED);
        }
        if intent.component.is_none() && needs_choice(&intent, &found) {
            let beginning = Beginning {
                intent,
                mime_type,
                caller,
                result_to,
            };
            self.choose_for(beginning, found);
            return Ok(STARTED);
        }
        if found.is_empty() && is_for_settings(&intent) {
            let action = intent.action.as_deref().unwrap_or_default();
            self.desk.open_settings(action).map_err(Error::Store)?;
            if let Some(to) = result_to.filter(|to| to.request >= 0) {
                self.give_result(to, RESULT_CANCELED, None);
            }
            return Ok(STARTED);
        }
        if found.is_empty() {
            tracing::info!(?intent, "nothing answers intent");
            return Ok(NOT_FOUND);
        }
        let info = found.swap_remove(0);
        tracing::debug!(name = ?info.component.item.name, ?intent, "starts activity");
        let user = info.component.application.uid as u32;
        let is_foreign = caller.is_some_and(|caller| caller.user != user);
        if is_foreign && !info.component.is_exported {
            return Ok(PERMISSION_DENIED);
        }
        let from = caller.map_or(ANY_USER_GRANT, |caller| caller.user);
        self.let_open_all(from, user, &intent);
        let caller = caller.and_then(|caller| {
            let packages = self.packages.lock();
            let mut of_user = packages.of_user(caller.user);
            of_user.next().map(|app| app.name().to_owned())
        });
        intent.component = Some(ComponentName {
            package: info.component.item.package_name.clone().unwrap_or_default(),
            class: info.component.item.name.clone().unwrap_or_default(),
        });
        let device = self.device.lock().clone();
        let mut state = self.state.lock();
        let around = result_to
            .as_ref()
            .and_then(|to| state.tasks.activity(&to.activity))
            .map(|activity| activity.task);
        let task = self.find_task(&mut state, &intent, &info, around, &device);
        if self.reuse(&mut state, task, &intent, &info) {
            return Ok(STARTED);
        }
        let activity = Activity {
            token: Binder::new(Token("android.app.IActivityToken")),
            identity: self.next_identity(),
            task,
            info,
            intent,
            caller,
            process: 0,
            stage: Stage::Waiting,
            is_finishing: false,
            result_to: result_to.filter(|to| to.request >= 0),
            results: Vec::new(),
            state: None,
            configuration: None,
            sizes: None,
        };
        let token = activity.token.clone();
        let covered = state.tasks.task(task).and_then(|task| {
            task.activities
                .iter()
                .rev()
                .find(|activity| !activity.is_finishing)
                .cloned()
        });
        if let Some(found) = state.tasks.task_mut(task) {
            found.activities.push(activity);
        }
        if let Some(covered) = covered {
            pause(&state, &covered);
        }
        if let Err(error) = self.launch(&mut state, &token) {
            self.uncover(&mut state, &token);
            state.tasks.remove(&token);
            return Err(error);
        }
        Ok(STARTED)
    }

    fn address_for_desk<'a>(
        &self,
        intent: &'a Intent,
        found: Option<&ActivityInfo>,
    ) -> Option<&'a str> {
        const VIEW: [&str; 2] = ["android.intent.action.VIEW", "android.intent.action.SENDTO"];
        const SCHEMES: [&str; 3] = ["http", "https", "mailto"];
        let is_view = VIEW.contains(&intent.action.as_deref()?);
        let address = intent.data.as_ref()?;
        let is_open = intent.component.is_none() && intent.package.is_none();
        let is_known = SCHEMES.contains(&address.scheme()?);
        let is_for_app = found.is_some_and(|info| self.knows_host(info, address));
        (is_view && is_open && is_known && !is_for_app).then_some(address.0.as_str())
    }

    fn find_task(
        &self,
        state: &mut State,
        intent: &Intent,
        info: &ActivityInfo,
        around: Option<i32>,
        device: &crate::Device,
    ) -> i32 {
        let is_apart = matches!(
            info.launch_mode,
            LAUNCH_SINGLE_TASK | LAUNCH_SINGLE_INSTANCE
        );
        if intent.flags & NEW_TASK == 0
            && !is_apart
            && let Some(around) = around
        {
            return around;
        }
        const MULTIPLE_TASK: i32 = 0x0800_0000;
        const NEW_DOCUMENT: i32 = 0x0008_0000;
        let affinity = info.task_affinity.clone();
        if intent.flags & (MULTIPLE_TASK | NEW_DOCUMENT) == 0 {
            let known = state.tasks.tasks.iter().find(|task| {
                task.affinity.is_some()
                    && task.affinity == affinity
                    && task.activities.iter().any(|activity| {
                        activity.info.component.application.uid == info.component.application.uid
                    })
            });
            if let Some(known) = known {
                return known.number;
            }
        }
        let number = state.tasks.next_number();
        let orientation = info.screen_orientation;
        let keeps_size = keeps_size(info);
        let package = info.component.item.package_name.as_deref();
        let is_tapped = {
            let packages = self.packages.lock();
            let app = package.and_then(|package| packages.get(package));
            app.is_some_and(|app| app.is_made_with_unity() && !app.expects_pointer())
        };
        let (width, height) = match keeps_size {
            true => device.whole_size(!PORTRAIT.contains(&orientation)),
            false => device.first_size(LANDSCAPE.contains(&orientation)),
        };
        state.tasks.tasks.push(Task {
            number,
            affinity,
            width,
            height,
            keeps_size,
            is_tapped,
            activities: Vec::new(),
        });
        number
    }

    fn reuse(&self, state: &mut State, task: i32, intent: &Intent, info: &ActivityInfo) -> bool {
        let Some(found) = state.tasks.task(task) else {
            return false;
        };
        if intent.flags & CLEAR_TASK != 0 && intent.flags & NEW_TASK != 0 {
            let all: Vec<_> = found.activities.clone();
            all.iter().for_each(|activity| destroy(state, activity));
            return false;
        }
        let name = &info.component.item.name;
        let is_same = |activity: &&Activity| {
            !activity.is_finishing && activity.info.component.item.name == *name
        };
        let top = found
            .activities
            .iter()
            .rev()
            .find(|activity| !activity.is_finishing);
        let is_launcher = intent.has_category("android.intent.category.LAUNCHER");
        if is_launcher && top.is_some() {
            return true;
        }
        let wants_top = info.launch_mode == LAUNCH_SINGLE_TOP || intent.flags & SINGLE_TOP != 0;
        let clears = matches!(
            info.launch_mode,
            LAUNCH_SINGLE_TASK | LAUNCH_SINGLE_INSTANCE
        ) || intent.flags & CLEAR_TOP != 0;
        let target = match top.filter(is_same) {
            Some(top) if wants_top || clears => top.clone(),
            _ if clears => match found.activities.iter().rev().find(is_same) {
                Some(known) => known.clone(),
                None => return false,
            },
            _ => return false,
        };
        let above: Vec<_> = found
            .activities
            .iter()
            .skip_while(|activity| activity.token != target.token)
            .skip(1)
            .cloned()
            .collect();
        for activity in &above {
            destroy(state, activity);
        }
        let new_intent = rikka_android_types::ReferrerIntent {
            intent: intent.clone(),
            referrer: None,
            caller: None,
        };
        let mut items = self.reconfigure(state, &target.token);
        items.extend([
            TransactionItem::NewIntents {
                activity: target.token.clone(),
                intents: vec![Some(new_intent)],
                resumes: true,
            },
            resume(&target),
        ]);
        schedule(state, &target, items);
        true
    }

    pub(crate) fn launch(self: &Arc<Self>, state: &mut State, token: &Binder) -> Result<(), Error> {
        let Some(activity) = state.tasks.activity(token) else {
            return Ok(());
        };
        let component = &activity.info.component;
        let application = component.application.clone();
        let name = component.process_name.clone().unwrap_or_default();
        let user = application.uid as u32;
        let process = match state.processes.find(&name, user) {
            Some((number, _)) => number,
            None => self.start_process(state, &name, &application, user)?,
        };
        let thread = state
            .processes
            .get(process)
            .and_then(|process| process.thread.clone());
        if let Some(activity) = state.tasks.activity_mut(token) {
            activity.process = process;
        }
        if let Some(thread) = thread {
            self.launch_in(state, token, &thread);
        }
        Ok(())
    }

    pub(crate) fn task_configuration(&self, task: &Task) -> Configuration {
        self.device.lock().configuration(task.width, task.height)
    }

    pub(crate) fn launch_in(
        self: &Arc<Self>,
        state: &mut State,
        token: &Binder,
        thread: &IApplicationThreadProxy,
    ) {
        let Some(activity) = state.tasks.activity(token).cloned() else {
            return;
        };
        let Some(task) = state.tasks.task(activity.task) else {
            return;
        };
        let bounds = Rect::of_size(task.width, task.height);
        let configuration = self.task_configuration(task);
        let controller =
            IActivityClientControllerServer(ActivityClientController(Arc::clone(self)));
        let results = activity
            .results
            .iter()
            .cloned()
            .map(Some)
            .collect::<Vec<_>>();
        let launch = ActivityLaunch {
            token: Some(activity.token.clone()),
            identity: activity.identity,
            override_configuration: Some(configuration.clone()),
            configuration: Some(configuration.clone()),
            referrer: activity.caller.clone(),
            process_state: TOP,
            state: activity.state.clone(),
            results: (!results.is_empty()).then_some(results),
            is_forward: true,
            assist_token: Some(activity.token.clone()),
            shareable_token: Some(activity.token.clone()),
            controller: Some(Binder::new(controller)),
            window: Some(ActivityWindowInfo {
                is_embedded: false,
                task_bounds: bounds.clone(),
                fragment_bounds: bounds,
            }),
            intent: Some(activity.intent.clone()),
            info: Some(activity.info.clone()),
            ..ActivityLaunch::default()
        };
        let transaction = ClientTransaction(vec![
            TransactionItem::Launch(Box::new(launch)),
            resume(&activity),
        ]);
        match thread.schedule_transaction(&Some(transaction)) {
            Ok(()) => {
                if let Some(activity) = state.tasks.activity_mut(token) {
                    activity.stage = Stage::Launched;
                    activity.results.clear();
                    activity.configuration = Some(configuration);
                }
            }
            Err(error) => tracing::warn!(%error, "failed to launch activity"),
        }
    }

    fn hand_back(self: &Arc<Self>, token: &Binder, data: &Intent) {
        let user = |activity: &Activity| activity.info.component.application.uid as u32;
        let users = {
            let state = self.state.lock();
            let from = state.tasks.activity(token);
            let to = from.and_then(|from| from.result_to.as_ref());
            let to = to.and_then(|to| state.tasks.activity(&to.activity));
            from.map(user).zip(to.map(user))
        };
        if let Some((from, to)) = users {
            self.let_open_all(from, to, data);
        }
    }

    pub(crate) fn finish(
        self: &Arc<Self>,
        token: &Binder,
        code: i32,
        data: Option<Intent>,
        ends_task: bool,
    ) -> bool {
        if let Some(data) = &data {
            self.hand_back(token, data);
        }
        let mut state = self.state.lock();
        let Some(activity) = state.tasks.activity_mut(token) else {
            return false;
        };
        if activity.is_finishing {
            return true;
        }
        activity.is_finishing = true;
        let activity = activity.clone();
        if let Some(to) = &activity.result_to {
            let result = ResultInfo {
                who: to.who.clone(),
                request: to.request,
                result: code,
                data,
                caller: None,
            };
            if let Some(waiting) = state.tasks.activity_mut(&to.activity) {
                waiting.results.push(result);
            }
        }
        if ends_task {
            let others = state.tasks.task(activity.task);
            let others: Vec<_> = others
                .map(|task| task.activities.clone())
                .unwrap_or_default();
            for other in others.iter().filter(|other| other.token != *token) {
                destroy(&mut state, other);
            }
        }
        if activity.stage >= Stage::Paused || activity.stage == Stage::Waiting {
            self.uncover(&mut state, token);
            destroy(&mut state, &activity);
        } else {
            let pause = TransactionItem::Pause {
                activity: activity.token.clone(),
                is_finishing: true,
            };
            schedule(&state, &activity, vec![pause]);
        }
        true
    }

    fn uncover(self: &Arc<Self>, state: &mut State, token: &Binder) {
        let Some(below) = state.tasks.below(token).cloned() else {
            return;
        };
        if below.stage == Stage::Waiting {
            return;
        }
        let mut items = self.reconfigure(state, &below.token);
        if !below.results.is_empty() {
            items.push(TransactionItem::Results {
                activity: below.token.clone(),
                results: below.results.iter().cloned().map(Some).collect(),
            });
            if let Some(below) = state.tasks.activity_mut(&below.token) {
                below.results.clear();
            }
        }
        items.push(resume(&below));
        schedule(state, &below, items);
    }
}

fn needs_choice(intent: &Intent, found: &[ActivityInfo]) -> bool {
    match found {
        [] => !desktop_choices(intent).is_empty(),
        [_] => false,
        _ => {
            let package = |info: &ActivityInfo| info.component.item.package_name.clone();
            let first = package(&found[0]);
            intent.package.is_none() && found.iter().any(|info| package(info) != first)
        }
    }
}

impl State {
    fn stop_covered(&mut self, token: &Binder) {
        const OPAQUE: i32 = -1;
        let mut windows = self.windows.iter();
        let window = windows.find(|window| {
            let attributes = &window.attributes;
            attributes.token.as_ref() == Some(token) && attributes.kind == BASE_WINDOW
        });
        let Some(window) = window else {
            return;
        };
        let has_all =
            window.attributes.width == MATCH_PARENT && window.attributes.height == MATCH_PARENT;
        if window.attributes.format != OPAQUE || !has_all {
            return;
        }
        let task = self.tasks.activity(token).map(|activity| activity.task);
        let Some(task) = task.and_then(|task| self.tasks.task(task)) else {
            return;
        };
        let below = task
            .activities
            .iter()
            .take_while(|activity| activity.token != *token)
            .filter(|activity| activity.stage == Stage::Paused && !activity.is_finishing);
        for activity in below {
            let stop = TransactionItem::Stop {
                activity: activity.token.clone(),
            };
            schedule(self, activity, vec![stop]);
        }
    }
}

pub(crate) fn resume(activity: &Activity) -> TransactionItem {
    TransactionItem::Resume {
        activity: activity.token.clone(),
        process_state: TOP,
        is_forward: true,
    }
}

fn pause(state: &State, activity: &Activity) {
    if activity.stage == Stage::Waiting {
        return;
    }
    let pause = TransactionItem::Pause {
        activity: activity.token.clone(),
        is_finishing: false,
    };
    schedule(state, activity, vec![pause]);
}

pub(crate) fn destroy(state: &mut State, activity: &Activity) {
    if activity.stage == Stage::Waiting {
        state.tasks.remove(&activity.token);
        return;
    }
    if let Some(activity) = state.tasks.activity_mut(&activity.token) {
        activity.is_finishing = true;
    }
    let destroy = TransactionItem::Destroy {
        activity: activity.token.clone(),
        is_finishing: true,
    };
    schedule(state, activity, vec![destroy]);
}

pub(crate) fn schedule(state: &State, activity: &Activity, items: Vec<TransactionItem>) {
    let process = state.processes.get(activity.process);
    let Some(thread) = process.and_then(|process| process.thread.as_ref()) else {
        return;
    };
    if let Err(error) = thread.schedule_transaction(&Some(ClientTransaction(items))) {
        tracing::debug!(%error, "failed to reach app");
    }
}

pub(crate) struct ActivityTaskManager(pub(crate) Arc<System>);

impl ActivityTaskManager {
    #[allow(clippy::too_many_arguments)]
    fn begin(
        &self,
        caller: Caller,
        intent: Option<Intent>,
        mime_type: Option<String>,
        result_to: Option<Binder>,
        who: Option<String>,
        request: i32,
    ) -> Result<i32> {
        let intent = intent.ok_or_else(|| {
            rikka_android_binder::Error::exception(Exception::NullPointer, "intent is missing")
        })?;
        let beginning = Beginning {
            intent,
            mime_type,
            caller: Some(caller),
            result_to: result_to.map(|activity| ResultTo {
                activity,
                who,
                request,
            }),
        };
        self.0.start_activity(beginning).map_err(into_exception)
    }
}

pub(crate) fn into_exception(error: Error) -> rikka_android_binder::Error {
    match error {
        Error::Binder(error) => error,
        error => rikka_android_binder::Error::exception(Exception::IllegalState, error.to_string()),
    }
}

impl IActivityTaskManager for ActivityTaskManager {
    fn start_activity(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<String>,
        _: Option<String>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        result_to: Option<Binder>,
        who: Option<String>,
        request: i32,
        _: i32,
        _: Option<ProfilerInfo>,
        _: Option<Bundle>,
    ) -> Result<i32> {
        self.begin(caller, intent, mime_type, result_to, who, request)
    }

    fn start_activity_as_user(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<String>,
        _: Option<String>,
        intent: Option<Intent>,
        mime_type: Option<String>,
        result_to: Option<Binder>,
        who: Option<String>,
        request: i32,
        _: i32,
        _: Option<ProfilerInfo>,
        _: Option<Bundle>,
        _: i32,
    ) -> Result<i32> {
        self.begin(caller, intent, mime_type, result_to, who, request)
    }

    fn start_activities(
        &self,
        caller: Caller,
        _: Option<Binder>,
        _: Option<String>,
        _: Option<String>,
        intents: Vec<Intent>,
        mime_types: Vec<String>,
        result_to: Option<Binder>,
        _: Option<Bundle>,
        _: i32,
    ) -> Result<i32> {
        let mut result = STARTED;
        for (index, intent) in intents.into_iter().enumerate() {
            let mime_type = mime_types.get(index).cloned();
            result = self.begin(caller, Some(intent), mime_type, result_to.clone(), None, -1)?;
        }
        Ok(result)
    }

    fn start_activity_intent_sender(
        &self,
        _: Caller,
        _: Option<Binder>,
        sender: Option<Binder>,
        _: Option<Binder>,
        filling: Option<Intent>,
        _: Option<String>,
        result_to: Option<Binder>,
        who: Option<String>,
        request: i32,
        flags_mask: i32,
        flags: i32,
        _: Option<Bundle>,
    ) -> Result<i32> {
        let pending = sender.and_then(|sender| self.0.pending_intents.find(&sender));
        let firing = Firing {
            filling,
            result_to: result_to.map(|activity| ResultTo {
                activity,
                who,
                request,
            }),
            flags_mask,
            flags,
            ..Firing::default()
        };
        Ok(pending.map_or(pending_intents::CANCELED, |pending| pending.fire(firing)))
    }

    fn get_activity_client_controller(&self, _: Caller) -> Result<Option<Binder>> {
        let controller = ActivityClientController(Arc::clone(&self.0));
        Ok(Some(Binder::new(IActivityClientControllerServer(
            controller,
        ))))
    }

    fn is_top_activity_immersive(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn is_in_lock_task_mode(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn get_lock_task_mode_state(&self, _: Caller) -> Result<i32> {
        Ok(0)
    }

    fn get_app_tasks(&self, _: Caller, _: Option<String>) -> Result<Vec<Binder>> {
        Ok(Vec::new())
    }

    fn get_app_task_thumbnail_size(&self, _: Caller) -> Result<Option<Point>> {
        Ok(Some(Point { x: 256, y: 256 }))
    }

    fn register_task_stack_listener(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn get_last_resumed_activity_user_id(&self, _: Caller) -> Result<i32> {
        Ok(0)
    }

    fn get_tasks(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        let _ = data;
        answer.i32(0);
        Ok(())
    }

    fn get_device_configuration_info(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        const GLES: i32 = 0x0003_0002;
        answer.i32(1);
        [3, 2, 1, 0, GLES]
            .into_iter()
            .for_each(|word| answer.i32(word));
        Ok(())
    }

    fn release_some_activities(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }
}

pub(crate) struct ActivityClientController(pub(crate) Arc<System>);

impl ActivityClientController {
    fn enter(&self, token: Option<Binder>, stage: Stage) {
        let Some(token) = token else {
            return;
        };
        let mut state = self.0.state.lock();
        if let Some(activity) = state.tasks.activity_mut(&token) {
            activity.stage = stage;
        }
    }

    fn with<T>(
        &self,
        token: Option<&Binder>,
        read: impl FnOnce(&State, &Activity) -> T,
    ) -> Option<T> {
        let state = self.0.state.lock();
        let activity = state.tasks.activity(token?)?;
        Some(read(&state, activity))
    }
}

impl IActivityClientController for ActivityClientController {
    fn activity_idle(
        &self,
        _: Caller,
        token: Option<Binder>,
        _: Option<Configuration>,
        _: bool,
    ) -> Result<()> {
        if let Some(token) = token {
            self.0.state.lock().stop_covered(&token);
        }
        Ok(())
    }

    fn activity_resumed(&self, _: Caller, token: Option<Binder>, _: bool) -> Result<()> {
        self.enter(token, Stage::Resumed);
        Ok(())
    }

    fn activity_refreshed(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn activity_top_resumed_state_lost(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn activity_paused(&self, _: Caller, token: Option<Binder>) -> Result<()> {
        self.enter(token.clone(), Stage::Paused);
        let Some(token) = token else {
            return Ok(());
        };
        let mut state = self.0.state.lock();
        let Some(activity) = state.tasks.activity(&token).cloned() else {
            return Ok(());
        };
        if activity.is_finishing {
            self.0.uncover(&mut state, &token);
            destroy(&mut state, &activity);
        }
        Ok(())
    }

    fn activity_stopped(&self, _: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let token = data.binder()?;
        self.enter(token, Stage::Stopped);
        Ok(())
    }

    fn activity_destroyed(&self, _: Caller, token: Option<Binder>) -> Result<()> {
        if let Some(token) = token {
            let mut state = self.0.state.lock();
            state.tasks.remove(&token);
            self.0.show(&mut state);
            drop(state);
            self.0.lifetimes.look_again();
        }
        Ok(())
    }

    fn activity_local_relaunch(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn activity_relaunched(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn report_size_configurations(
        &self,
        _: Caller,
        token: Option<Binder>,
        sizes: Option<SizeBuckets>,
    ) -> Result<()> {
        let mut state = self.0.state.lock();
        let activity = token.and_then(|token| state.tasks.activity_mut(&token));
        if let Some(activity) = activity {
            activity.sizes = sizes;
        }
        Ok(())
    }

    fn move_activity_task_to_back(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<bool> {
        Ok(false)
    }

    fn should_up_recreate_task(
        &self,
        _: Caller,
        token: Option<Binder>,
        affinity: Option<String>,
    ) -> Result<bool> {
        let is_other = self.with(token.as_ref(), |_, activity| {
            activity.info.task_affinity != affinity
        });
        Ok(is_other.unwrap_or(false))
    }

    fn finish_activity(
        &self,
        _: Caller,
        token: Option<Binder>,
        code: i32,
        data: Option<Intent>,
        task: i32,
    ) -> Result<bool> {
        let ends_task = task == FINISH_TASK_WITH_ACTIVITY;
        Ok(token.is_some_and(|token| self.0.finish(&token, code, data, ends_task)))
    }

    fn finish_activity_affinity(&self, _: Caller, token: Option<Binder>) -> Result<bool> {
        Ok(token.is_some_and(|token| self.0.finish(&token, CANCELED, None, true)))
    }

    fn is_top_of_task(&self, _: Caller, token: Option<Binder>) -> Result<bool> {
        let is_top = self.with(token.as_ref(), |state, activity| {
            let task = state.tasks.task(activity.task)?;
            let top = task
                .activities
                .iter()
                .rev()
                .find(|activity| !activity.is_finishing)?;
            Some(top.token == activity.token)
        });
        Ok(is_top.flatten().unwrap_or(false))
    }

    fn will_activity_be_visible(&self, caller: Caller, token: Option<Binder>) -> Result<bool> {
        self.is_top_of_task(caller, token)
    }

    fn get_display_id(&self, _: Caller, _: Option<Binder>) -> Result<i32> {
        Ok(0)
    }

    fn get_task_for_activity(
        &self,
        _: Caller,
        token: Option<Binder>,
        only_root: bool,
    ) -> Result<i32> {
        let task = self.with(token.as_ref(), |state, activity| {
            let task = state.tasks.task(activity.task)?;
            let is_root = task
                .activities
                .first()
                .is_some_and(|root| root.token == activity.token);
            (is_root || !only_root).then_some(task.number)
        });
        Ok(task.flatten().unwrap_or(-1))
    }

    fn get_activity_token_below(&self, _: Caller, token: Option<Binder>) -> Result<Option<Binder>> {
        let state = self.0.state.lock();
        let below = token.and_then(|token| state.tasks.below(&token));
        Ok(below.map(|below| below.token.clone()))
    }

    fn get_calling_activity(
        &self,
        _: Caller,
        token: Option<Binder>,
    ) -> Result<Option<ComponentName>> {
        let caller = self.with(token.as_ref(), |state, activity| {
            let to = activity.result_to.as_ref()?;
            state.tasks.activity(&to.activity)?.intent.component.clone()
        });
        Ok(caller.flatten())
    }

    fn get_calling_package(&self, _: Caller, token: Option<Binder>) -> Result<Option<String>> {
        let caller = self.with(token.as_ref(), |state, activity| {
            let to = activity.result_to.as_ref()?;
            Some(state.tasks.activity(&to.activity)?.package().to_owned())
        });
        Ok(caller.flatten())
    }

    fn get_launched_from_package(
        &self,
        _: Caller,
        token: Option<Binder>,
    ) -> Result<Option<String>> {
        Ok(self
            .with(token.as_ref(), |_, activity| activity.caller.clone())
            .flatten())
    }

    fn set_requested_orientation(
        &self,
        _: Caller,
        token: Option<Binder>,
        orientation: i32,
    ) -> Result<()> {
        let mut state = self.0.state.lock();
        let Some(activity) = token.and_then(|token| state.tasks.activity_mut(&token)) else {
            return Ok(());
        };
        activity.info.screen_orientation = orientation;
        let number = activity.task;
        let Some(task) = state.tasks.task(number) else {
            return Ok(());
        };
        let (width, height) = (task.width, task.height);
        let is_wrong = match width > height {
            true => PORTRAIT.contains(&orientation),
            false => LANDSCAPE.contains(&orientation),
        };
        if is_wrong {
            self.0.desktop.resize(number, (height, width));
        }
        Ok(())
    }

    fn get_requested_orientation(&self, _: Caller, token: Option<Binder>) -> Result<i32> {
        let orientation = self.with(token.as_ref(), |_, activity| {
            activity.info.screen_orientation
        });
        Ok(orientation.unwrap_or(-1))
    }

    fn convert_from_translucent(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(true)
    }

    fn convert_to_translucent(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Option<Bundle>,
    ) -> Result<bool> {
        Ok(true)
    }

    fn is_immersive(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(false)
    }

    fn set_immersive(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<()> {
        Ok(())
    }

    fn set_task_description(&self, _: Caller, _: &mut Reader, _: &mut Writer) -> Result<()> {
        Ok(())
    }

    fn is_root_voice_interaction(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(false)
    }

    fn set_show_when_locked(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<()> {
        Ok(())
    }

    fn set_turn_screen_on(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<()> {
        Ok(())
    }

    fn report_activity_fully_drawn(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<()> {
        Ok(())
    }

    fn override_activity_transition(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: bool,
        _: i32,
        _: i32,
        _: i32,
    ) -> Result<()> {
        Ok(())
    }

    fn override_pending_transition(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Option<String>,
        _: i32,
        _: i32,
        _: i32,
    ) -> Result<()> {
        Ok(())
    }

    fn set_recents_screenshot_enabled(&self, _: Caller, _: Option<Binder>, _: bool) -> Result<()> {
        Ok(())
    }

    fn on_back_pressed(&self, _: Caller, token: Option<Binder>, _: Option<Binder>) -> Result<()> {
        if let Some(token) = token {
            self.0.finish(&token, CANCELED, None, false);
        }
        Ok(())
    }

    fn splash_screen_attached(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn enable_task_locale_override(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }
}
