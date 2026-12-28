use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rikka_android_binder::{
    Binder, Caller, Parcelable as _, Reader, Result, Writer, from_bytes, to_bytes,
};
use rikka_android_interfaces::android::app::job::{
    IJobCallback, IJobCallbackServer, IJobScheduler, IJobServiceProxy,
};
use rikka_android_interfaces::android::app::{IServiceConnection, IServiceConnectionServer};
use rikka_android_types::{
    ComponentName, Intent, JobInfo, JobParameters, JobWorkItem, Notification, ParceledList, Uri,
};
use rikka_sync::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

use crate::System;
use crate::observers::is_inside;
use crate::running_services::{CREATES, Wanted};

const THREAD: &str = "rikka-android-jobs";
const JOB_CLASS: &str = "android.app.job.JobInfo";
const SUCCESS: i32 = 1;
const FAILURE: i32 = 0;
const LINEAR: i32 = 0;
const NO_REASON: i32 = -1;
const CANCELED: i32 = 0;
const CANCELED_BY_APP: i32 = 1;
const IS_EXPEDITED: i32 = 1 << 4;
const IS_WISHED_BY_PERSON: i32 = 1 << 5;
const STOP_PATIENCE: Duration = Duration::from_secs(8);
const LEAST_BACKOFF: u64 = 10_000;
const LONGEST_BACKOFF: Duration = Duration::from_secs(5 * 60 * 60);
const NETWORK_PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Key {
    user: u32,
    namespace: Option<String>,
    number: i32,
}

#[derive(Debug)]
struct Job {
    key: Key,
    info: JobInfo,
    due: Instant,
    changed: BTreeSet<Uri>,
    changed_since: Option<Instant>,
    failures: u32,
    waiting: Vec<JobWorkItem>,
    given: Vec<JobWorkItem>,
    run: Option<Arc<Run>>,
}

#[derive(Debug)]
struct Run {
    key: Key,
    changed: BTreeSet<Uri>,
    system: Weak<System>,
    has_begun: AtomicBool,
    connection: Mutex<Option<Binder>>,
    service: Mutex<Option<IJobServiceProxy>>,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    key: Key,
    info: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Jobs {
    file: PathBuf,
    jobs: Mutex<Vec<Job>>,
    ending: Mutex<Vec<(Arc<Run>, Instant)>>,
    changed: Condvar,
}

fn milliseconds(value: i64) -> Duration {
    Duration::from_millis(value.max(0) as u64)
}

fn first_due(info: &JobInfo) -> Instant {
    let delay = match info.is_periodic {
        true => milliseconds(info.interval - info.flexibility),
        false if info.has_least_delay => milliseconds(info.least_delay),
        false => Duration::ZERO,
    };
    Instant::now() + delay
}

impl Job {
    fn new(key: Key, info: JobInfo) -> Self {
        Self {
            key,
            due: first_due(&info),
            info,
            changed: BTreeSet::new(),
            changed_since: None,
            failures: 0,
            waiting: Vec::new(),
            given: Vec::new(),
            run: None,
        }
    }
}

impl Jobs {
    pub(crate) fn load(file: PathBuf) -> crate::Result<Self> {
        let kept: Vec<Kept> = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        let jobs = kept.into_iter().filter_map(|kept| {
            let info = from_bytes(&kept.info)
                .inspect_err(|error| tracing::warn!(%error, "failed to read kept job"));
            Some(Job::new(kept.key, info.ok()?))
        });
        Ok(Self {
            file,
            jobs: Mutex::new(jobs.collect()),
            ending: Mutex::default(),
            changed: Condvar::default(),
        })
    }

    fn save(&self, jobs: &[Job]) {
        let kept: Vec<_> = jobs
            .iter()
            .filter(|job| job.info.is_persisted)
            .filter_map(|job| {
                Some(Kept {
                    key: job.key.clone(),
                    info: to_bytes(&job.info).ok()?,
                })
            })
            .collect();
        let saved = serde_json::to_vec(&kept)
            .map_err(io::Error::other)
            .and_then(|bytes| rikka_fs::Replace::new(&self.file).private().write(bytes));
        if let Err(error) = saved {
            tracing::error!(%error, "failed to keep jobs");
        }
    }

    fn add(&self, key: Key, info: JobInfo, work: Option<JobWorkItem>) {
        let mut jobs = self.jobs.lock();
        let known = jobs
            .iter()
            .position(|job| job.key == key)
            .map(|at| jobs.remove(at));
        let mut replaced = None;
        let (mut waiting, run) = match known {
            Some(known) if work.is_some() => (known.waiting, known.run),
            Some(known) => {
                replaced = known.run.map(|run| (run, known.info));
                (Vec::new(), None)
            }
            None => (Vec::new(), None),
        };
        waiting.extend(work);
        let is_persisted = info.is_persisted;
        jobs.push(Job {
            waiting,
            run,
            ..Job::new(key, info)
        });
        if is_persisted {
            self.save(&jobs);
        }
        drop(jobs);
        if let Some((run, info)) = replaced {
            self.stop(&run, &info);
        }
        self.changed.notify_all();
    }

    pub(crate) fn content_changed(&self, addresses: &[Uri]) {
        const USUAL_DELAY: Duration = Duration::from_secs(10);
        const LONGEST_DELAY: Duration = Duration::from_secs(120);
        let given = |time: i64, usual| match time {
            ..=0 => usual,
            time => milliseconds(time),
        };
        let now = Instant::now();
        let mut jobs = self.jobs.lock();
        for job in jobs.iter_mut() {
            let heard = addresses
                .iter()
                .filter(|address| job.info.waits_for(address));
            let before = job.changed.len();
            job.changed.extend(heard.cloned());
            if job.changed.len() == before {
                continue;
            }
            let since = *job.changed_since.get_or_insert(now);
            let next = now + given(job.info.content_delay, USUAL_DELAY);
            let latest = since + given(job.info.longest_content_delay, LONGEST_DELAY);
            job.due = next.min(latest);
        }
        self.changed.notify_all();
    }

    fn remove(&self, is_meant: impl Fn(&Key) -> bool) {
        let mut jobs = self.jobs.lock();
        let gone: Vec<_> = jobs.extract_if(.., |job| is_meant(&job.key)).collect();
        if gone.iter().any(|job| job.info.is_persisted) {
            self.save(&jobs);
        }
        drop(jobs);
        for job in gone {
            job.run.inspect(|run| self.stop(run, &job.info));
        }
    }

    fn stop(&self, run: &Arc<Run>, info: &JobInfo) {
        if run.stop(info) {
            let until = Instant::now() + STOP_PATIENCE;
            self.ending.lock().push((Arc::clone(run), until));
        } else {
            run.leave();
        }
    }

    fn ended(&self, run: &Run) {
        self.ending
            .lock()
            .retain(|(ending, _)| !std::ptr::eq(&**ending, run));
        let _jobs = self.jobs.lock();
        self.changed.notify_all();
    }

    fn ends(&self, key: &Key, now: Instant) -> Option<Instant> {
        let mut ending = self.ending.lock();
        ending.retain(|(run, until)| {
            let is_late = *until <= now;
            if is_late {
                run.leave();
            }
            !is_late
        });
        let own = ending.iter().filter(|(run, _)| run.key == *key);
        own.map(|(_, until)| *until).max()
    }

    pub(crate) fn are_running(&self) -> bool {
        self.jobs.lock().iter().any(|job| job.run.is_some())
    }

    fn finish(&self, run: &Run, has_failed: bool) {
        let mut jobs = self.jobs.lock();
        let is_meant = |job: &Job| {
            job.key == run.key
                && job
                    .run
                    .as_ref()
                    .is_some_and(|own| std::ptr::eq(&**own, run))
        };
        let Some(at) = jobs.iter().position(is_meant) else {
            return;
        };
        let job = &mut jobs[at];
        job.run = None;
        if has_failed {
            job.failures += 1;
            let first = Duration::from_millis((job.info.first_backoff as u64).max(LEAST_BACKOFF));
            let pause = match job.info.backoff_kind {
                LINEAR => first * job.failures,
                _ => first * 2_u32.saturating_pow(job.failures - 1),
            };
            job.due = Instant::now() + pause.min(LONGEST_BACKOFF);
            job.waiting.splice(0..0, std::mem::take(&mut job.given));
        } else if job.info.is_periodic {
            job.failures = 0;
            job.due = Instant::now() + milliseconds(job.info.interval);
        } else if !job.waiting.is_empty() {
            job.due = Instant::now();
        } else {
            let done = jobs.remove(at);
            if done.info.is_persisted {
                self.save(&jobs);
            }
        }
        self.changed.notify_all();
    }

    fn wait_for_due(&self, is_connected: impl Fn() -> bool) -> (Key, JobInfo, BTreeSet<Uri>) {
        let mut jobs = self.jobs.lock();
        loop {
            let now = Instant::now();
            let mut next = None;
            for job in jobs
                .iter_mut()
                .filter(|job| job.run.is_none() && job.may_begin())
            {
                if let Some(ends) = self.ends(&job.key, now) {
                    next = next.map_or(Some(ends), |next: Instant| Some(next.min(ends)));
                    continue;
                }
                if job.due <= now && job.info.network.is_some() && !is_connected() {
                    job.due = now + NETWORK_PATIENCE;
                }
                if job.due <= now {
                    job.changed_since = None;
                    let changed = std::mem::take(&mut job.changed);
                    return (job.key.clone(), job.info.clone(), changed);
                }
                next = next.map_or(Some(job.due), |next: Instant| Some(next.min(job.due)));
            }
            jobs = match next {
                Some(next) => self.changed.wait_timeout(jobs, next - now).0,
                None => self.changed.wait(jobs),
            };
        }
    }
}

trait Triggers {
    fn is_triggered(&self) -> bool;
    fn waits_for(&self, address: &Uri) -> bool;
}

impl Triggers for JobInfo {
    fn is_triggered(&self) -> bool {
        self.content.iter().flatten().flatten().next().is_some()
    }

    fn waits_for(&self, address: &Uri) -> bool {
        const HEARS_OF_ALL_BELOW: i32 = 1;
        let triggers = self.content.iter().flatten().flatten();
        triggers.into_iter().any(|trigger| {
            trigger.uri == *address
                || trigger.flags & HEARS_OF_ALL_BELOW != 0 && is_inside(&address.0, &trigger.uri.0)
        })
    }
}

impl Job {
    fn may_begin(&self) -> bool {
        !self.info.is_triggered() || !self.changed.is_empty()
    }
}

impl Run {
    fn parameters(self: &Arc<Self>, info: &JobInfo, system: &System) -> JobParameters {
        let authorities: BTreeSet<_> = self.changed.iter().filter_map(Uri::authority).collect();
        let authorities = authorities.into_iter().map(|name| Some(name.to_owned()));
        JobParameters {
            number: info.number,
            namespace: self.key.namespace.clone(),
            extras: info.extras.clone(),
            transient_extras: info.transient_extras.clone(),
            clip: info.clip.clone(),
            callback: Some(Binder::new(IJobCallbackServer(Callback(Arc::clone(self))))),
            is_expedited: info.flags & IS_EXPEDITED != 0,
            is_wished_by_person: info.flags & IS_WISHED_BY_PERSON != 0,
            network: info
                .network
                .as_ref()
                .and_then(|_| system.connectivity.lock().network()),
            internal_stop_reason: NO_REASON,
            changed: info
                .is_triggered()
                .then(|| self.changed.iter().cloned().map(Some).collect()),
            changed_authorities: info.is_triggered().then(|| authorities.collect()),
            ..JobParameters::default()
        }
    }

    fn stop(self: &Arc<Self>, info: &JobInfo) -> bool {
        let service = self.service.lock().clone();
        let (Some(service), Some(system)) = (service, self.system.upgrade()) else {
            return false;
        };
        let parameters = JobParameters {
            stop_reason: CANCELED_BY_APP,
            internal_stop_reason: CANCELED,
            ..self.parameters(info, &system)
        };
        service.stop_job(&Some(parameters)).is_ok()
    }

    fn leave(&self) {
        let connection = self.connection.lock().take();
        if let (Some(connection), Some(system)) = (connection, self.system.upgrade()) {
            system.unbind_from_service(&connection);
        }
    }

    fn finish(&self, has_failed: bool) {
        if let Some(system) = self.system.upgrade() {
            system.jobs.finish(self, has_failed);
        }
        self.leave();
    }
}

struct Connection {
    run: Arc<Run>,
    info: JobInfo,
}

impl IServiceConnection for Connection {
    fn connected(
        &self,
        _: Caller,
        _: Option<ComponentName>,
        service: Option<Binder>,
        _: Option<Binder>,
        is_dead: bool,
    ) -> Result<()> {
        let Some(service) = service.filter(|_| !is_dead).map(IJobServiceProxy) else {
            self.run.finish(true);
            if let Some(system) = self.run.system.upgrade() {
                system.jobs.ended(&self.run);
            }
            return Ok(());
        };
        if self.run.has_begun.swap(true, Ordering::Relaxed) {
            return Ok(());
        }
        *self.run.service.lock() = Some(service.clone());
        match self.run.system.upgrade() {
            Some(system) => service.start_job(&Some(self.run.parameters(&self.info, &system))),
            None => Ok(()),
        }
    }
}

struct Callback(Arc<Run>);

impl Callback {
    fn with_job<T>(&self, act: impl FnOnce(&mut Job) -> T) -> Option<T> {
        let system = self.0.system.upgrade()?;
        let mut jobs = system.jobs.jobs.lock();
        jobs.iter_mut().find(|job| job.key == self.0.key).map(act)
    }
}

impl IJobCallback for Callback {
    fn acknowledge_start_message(&self, _: Caller, _: i32, goes_on: bool) -> Result<()> {
        if !goes_on {
            self.0.finish(false);
        }
        Ok(())
    }

    fn acknowledge_stop_message(&self, _: Caller, _: i32, _: bool) -> Result<()> {
        if let Some(system) = self.0.system.upgrade() {
            system.jobs.ended(&self.0);
        }
        self.0.leave();
        Ok(())
    }

    fn job_finished(&self, _: Caller, _: i32, wants_again: bool) -> Result<()> {
        self.0.finish(wants_again);
        Ok(())
    }

    fn dequeue_work(&self, _: Caller, _: i32) -> Result<Option<JobWorkItem>> {
        let next = self.with_job(|job| {
            let next = (!job.waiting.is_empty()).then(|| job.waiting.remove(0));
            job.given.extend(next.clone());
            (next, job.given.is_empty())
        });
        let (next, is_done) = next.unwrap_or((None, true));
        if next.is_none() && is_done {
            self.0.finish(false);
        }
        Ok(next)
    }

    fn complete_work(&self, _: Caller, _: i32, work: i32) -> Result<bool> {
        let completed = self.with_job(|job| {
            let before = job.given.len();
            job.given.retain(|item| item.number != work);
            job.given.len() < before
        });
        Ok(completed.unwrap_or(false))
    }

    fn set_notification(&self, _: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let (_job, number) = (data.i32()?, data.i32()?);
        let said = data.optional(Notification::read)?;
        let system = self.0.system.upgrade();
        if let (Some(system), Some(said)) = (system, said)
            && let Some(package) = system.package_of(self.0.key.user)
        {
            system.notify(&package, None, number, &said);
        }
        Ok(())
    }
}

impl System {
    pub(crate) fn serve_jobs(self: &Arc<Self>) -> std::io::Result<()> {
        let jobs = Arc::clone(&self.jobs);
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                loop {
                    let is_connected = || {
                        let system = system.upgrade();
                        system.is_some_and(|system| system.connectivity.lock().network().is_some())
                    };
                    let (key, info, changed) = jobs.wait_for_due(is_connected);
                    let Some(system) = system.upgrade() else {
                        return;
                    };
                    system.do_job(key, info, changed);
                }
            })?;
        Ok(())
    }

    fn do_job(self: &Arc<Self>, key: Key, info: JobInfo, changed: BTreeSet<Uri>) {
        let run = Arc::new(Run {
            key: key.clone(),
            changed,
            system: Arc::downgrade(self),
            has_begun: AtomicBool::new(false),
            connection: Mutex::new(None),
            service: Mutex::new(None),
        });
        {
            let mut jobs = self.jobs.jobs.lock();
            let Some(job) = jobs.iter_mut().find(|job| job.key == key) else {
                return;
            };
            job.run = Some(Arc::clone(&run));
        }
        let wanted = Wanted::new(Intent {
            component: info.service.clone(),
            ..Intent::blank()
        });
        let connection = Binder::new(IServiceConnectionServer(Connection {
            run: Arc::clone(&run),
            info,
        }));
        *run.connection.lock() = Some(connection.clone());
        let caller = Caller {
            process: 0,
            user: key.user,
        };
        let bound = self.bind_to_service(caller, wanted, connection, CREATES);
        if !matches!(bound, Ok(true)) {
            tracing::warn!(?key, ?bound, "no service does the work an app wants done");
            self.jobs.remove(|known| *known == key);
        }
    }
}

pub(crate) struct JobScheduler(pub(crate) Arc<System>);

impl JobScheduler {
    fn list(&self, user: u32, namespace: Option<&Option<String>>) -> ParceledList {
        let jobs = self.0.jobs.jobs.lock();
        let own = jobs.iter().filter(|job| {
            job.key.user == user
                && namespace.is_none_or(|namespace| job.key.namespace == *namespace)
        });
        ParceledList::new(JOB_CLASS, own.map(|job| &job.info))
    }
}

impl IJobScheduler for JobScheduler {
    fn schedule(
        &self,
        caller: Caller,
        namespace: Option<String>,
        info: Option<JobInfo>,
    ) -> Result<i32> {
        let Some(info) = info else {
            return Ok(FAILURE);
        };
        let key = Key {
            user: caller.user,
            namespace,
            number: info.number,
        };
        self.0.jobs.add(key, info, None);
        Ok(SUCCESS)
    }

    fn enqueue(
        &self,
        caller: Caller,
        namespace: Option<String>,
        info: Option<JobInfo>,
        work: Option<JobWorkItem>,
    ) -> Result<i32> {
        let (Some(info), Some(mut work)) = (info, work) else {
            return Ok(FAILURE);
        };
        work.number = self.0.next_identity();
        let key = Key {
            user: caller.user,
            namespace,
            number: info.number,
        };
        self.0.jobs.add(key, info, Some(work));
        Ok(SUCCESS)
    }

    fn cancel(&self, caller: Caller, namespace: Option<String>, number: i32) -> Result<()> {
        let key = Key {
            user: caller.user,
            namespace,
            number,
        };
        self.0.jobs.remove(|known| *known == key);
        Ok(())
    }

    fn cancel_all(&self, caller: Caller) -> Result<()> {
        self.0.jobs.remove(|known| known.user == caller.user);
        Ok(())
    }

    fn cancel_all_in_namespace(&self, caller: Caller, namespace: Option<String>) -> Result<()> {
        self.0
            .jobs
            .remove(|known| known.user == caller.user && known.namespace == namespace);
        Ok(())
    }

    fn get_all_pending_jobs(
        &self,
        caller: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        const USUAL_NAMESPACE: Option<String> = None;
        answer.i32(1);
        answer.optional_string(None);
        answer.optional(
            Some(self.list(caller.user, Some(&USUAL_NAMESPACE))),
            |answer, list| {
                list.write(answer);
            },
        );
        Ok(())
    }

    fn get_all_pending_jobs_in_namespace(
        &self,
        caller: Caller,
        namespace: Option<String>,
    ) -> Result<Option<ParceledList>> {
        Ok(Some(self.list(caller.user, Some(&namespace))))
    }

    fn get_pending_job(
        &self,
        caller: Caller,
        namespace: Option<String>,
        number: i32,
    ) -> Result<Option<JobInfo>> {
        let key = Key {
            user: caller.user,
            namespace,
            number,
        };
        let jobs = self.0.jobs.jobs.lock();
        Ok(jobs
            .iter()
            .find(|job| job.key == key)
            .map(|job| job.info.clone()))
    }
}
