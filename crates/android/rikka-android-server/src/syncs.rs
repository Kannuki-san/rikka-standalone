use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rikka_android_binder::{Binder, Caller, Result, from_bytes, to_bytes};
use rikka_android_interfaces::android::app::{IServiceConnection, IServiceConnectionServer};
use rikka_android_interfaces::android::content::{
    ISyncAdapterProxy, ISyncContext, ISyncContextServer, ISyncStatusObserverProxy,
};
use rikka_android_package::Work;
use rikka_android_types::{
    Account, Bundle, ComponentName, Intent, PeriodicSync, SyncAdapterType, SyncInfo, SyncResult,
    Variant,
};
use rikka_sync::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

use crate::System;
use crate::packages::ANY_USER_GRANT;
use crate::running_services::{CREATES, Wanted};

const THREAD: &str = "rikka-android-syncs";
const SYNC_ADAPTER: &str = "android.content.SyncAdapter";
const IS_WISHED: &str = "force";
const IGNORES_SETTINGS: &str = "ignore_settings";
const IS_FIRST: &str = "initialize";
const UPLOADS_ONLY: &str = "upload";

const UNKNOWN: i32 = -1;
const NEVER: i32 = 0;
const POSSIBLE: i32 = 1;

const SETTINGS_CHANGED: i32 = 1;
const PENDING_CHANGED: i32 = 1 << 1;
const ACTIVE_CHANGED: i32 = 1 << 2;
const STATUS_CHANGED: i32 = 1 << 3;

const MOST_AT_ONCE: usize = 4;
const LEAST_PERIOD: i64 = 15 * 60;
const FIRST_PAUSE: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_secs(60 * 60);
const NETWORK_PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Period {
    extras: Vec<u8>,
    seconds: i64,
    last: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rule {
    name: String,
    kind: String,
    authority: String,
    is_possible: i32,
    is_automatic: bool,
    periods: Vec<Period>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kept {
    is_on: bool,
    rules: Vec<Rule>,
}

#[derive(Debug)]
struct Pending {
    number: i32,
    account: Account,
    authority: String,
    extras: Bundle,
    due: Instant,
    failures: u32,
    run: Option<(Arc<Run>, i64)>,
}

struct Run {
    number: i32,
    account: Account,
    authority: String,
    extras: Bundle,
    system: Weak<System>,
    has_begun: AtomicBool,
    connection: Mutex<Option<Binder>>,
    context: Mutex<Option<(ISyncAdapterProxy, Binder)>>,
}

#[derive(Debug)]
pub(crate) struct Syncs {
    file: PathBuf,
    kept: Mutex<Kept>,
    pending: Mutex<Vec<Pending>>,
    changed: Condvar,
    observers: Mutex<Vec<(i32, ISyncStatusObserverProxy)>>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Run")
            .field("number", &self.number)
            .field("authority", &self.authority)
            .finish_non_exhaustive()
    }
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

fn flat(extras: &Bundle) -> Vec<u8> {
    to_bytes(extras).unwrap_or_default()
}

fn unfold(bytes: &[u8]) -> Bundle {
    from_bytes(bytes).unwrap_or_default()
}

fn is_set(extras: &Bundle, name: &str) -> bool {
    extras.bool(name) == Some(true)
}

fn startable(pending: &[Pending]) -> impl Iterator<Item = usize> {
    let running = pending.iter().filter(|known| known.run.is_some());
    let running: Vec<_> = running.map(|known| known.authority.as_str()).collect();
    let has_room = running.len() < MOST_AT_ONCE;
    let all = pending.iter().enumerate();
    all.filter(move |(_, known)| {
        has_room && known.run.is_none() && !running.contains(&known.authority.as_str())
    })
    .map(|(at, _)| at)
}

impl Rule {
    fn new(account: &Account, authority: &str) -> Self {
        Self {
            name: account.name.clone().unwrap_or_default(),
            kind: account.kind.clone().unwrap_or_default(),
            authority: authority.to_owned(),
            is_possible: UNKNOWN,
            is_automatic: false,
            periods: Vec::new(),
        }
    }

    fn is_of(&self, account: &Account) -> bool {
        Some(&self.name) == account.name.as_ref() && Some(&self.kind) == account.kind.as_ref()
    }

    fn account(&self) -> Account {
        Account::new(&self.name, &self.kind)
    }
}

impl Syncs {
    pub(crate) fn load(file: PathBuf) -> crate::Result<Self> {
        let kept = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Kept {
                is_on: true,
                rules: Vec::new(),
            },
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            file,
            kept: Mutex::new(kept),
            pending: Mutex::default(),
            changed: Condvar::default(),
            observers: Mutex::default(),
        })
    }

    fn change<T>(&self, change: impl FnOnce(&mut Kept) -> T) -> T {
        let mut kept = self.kept.lock();
        let changed = change(&mut kept);
        let saved = serde_json::to_vec(&*kept)
            .map_err(io::Error::other)
            .and_then(|bytes| rikka_fs::Replace::new(&self.file).private().write(bytes));
        if let Err(error) = saved {
            tracing::error!(%error, "failed to keep what is synced");
        }
        changed
    }

    fn rule<T>(
        &self,
        account: &Account,
        authority: &str,
        change: impl FnOnce(&mut Rule) -> T,
    ) -> T {
        self.change(|kept| {
            let is_meant = |rule: &Rule| rule.is_of(account) && rule.authority == authority;
            let at = kept.rules.iter().position(is_meant).unwrap_or_else(|| {
                kept.rules.push(Rule::new(account, authority));
                kept.rules.len() - 1
            });
            change(&mut kept.rules[at])
        })
    }

    fn look(&self, account: &Account, authority: &str) -> Rule {
        let kept = self.kept.lock();
        let mut rules = kept.rules.iter();
        let found = rules.find(|rule| rule.is_of(account) && rule.authority == authority);
        found
            .cloned()
            .unwrap_or_else(|| Rule::new(account, authority))
    }

    fn tell(&self, what: i32) {
        self.observers.lock().retain(|(mask, observer)| {
            mask & what == 0 || observer.on_status_changed(&what).is_ok()
        });
    }

    fn add(&self, number: i32, account: &Account, authority: &str, extras: Bundle) {
        let mut pending = self.pending.lock();
        let is_same = |known: &Pending| {
            known.run.is_none()
                && known.account == *account
                && known.authority == authority
                && flat(&known.extras) == flat(&extras)
        };
        let now = Instant::now();
        match pending.iter_mut().find(|known| is_same(known)) {
            Some(known) => known.due = now,
            None => pending.push(Pending {
                number,
                account: account.clone(),
                authority: authority.to_owned(),
                extras,
                due: now,
                failures: 0,
                run: None,
            }),
        }
        self.changed.notify_all();
        drop(pending);
        self.tell(PENDING_CHANGED);
    }

    fn cancel(&self, is_meant: impl Fn(&Account, &str) -> bool) {
        let mut pending = self.pending.lock();
        let gone: Vec<_> = pending
            .extract_if(.., |known| is_meant(&known.account, &known.authority))
            .collect();
        drop(pending);
        for (run, _) in gone.into_iter().filter_map(|gone| gone.run) {
            run.cancel();
        }
        self.tell(PENDING_CHANGED | ACTIVE_CHANGED);
    }

    pub(crate) fn are_running(&self) -> bool {
        let pending = self.pending.lock();
        pending.iter().any(|known| known.run.is_some())
    }

    fn finish(&self, run: &Run, has_failed: bool) {
        let mut pending = self.pending.lock();
        let Some(at) = pending.iter().position(|known| known.number == run.number) else {
            return;
        };
        if has_failed {
            let known = &mut pending[at];
            let pause = FIRST_PAUSE * 2_u32.saturating_pow(known.failures);
            known.failures += 1;
            known.due = Instant::now() + pause.min(LONGEST_PAUSE);
            known.run = None;
        } else {
            pending.remove(at);
        }
        self.changed.notify_all();
        drop(pending);
        self.tell(ACTIVE_CHANGED | STATUS_CHANGED);
    }

    fn next_period(&self) -> Option<Duration> {
        let kept = self.kept.lock();
        let periods = kept.rules.iter().flat_map(|rule| &rule.periods);
        let left = periods.map(|period| (period.last + period.seconds * 1000 - now()).max(0));
        left.min().map(|left| Duration::from_millis(left as u64))
    }

    fn take_periods(&self) -> Vec<(Account, String, Bundle)> {
        if self.next_period().is_none_or(|left| !left.is_zero()) {
            return Vec::new();
        }
        self.change(|kept| {
            let now = now();
            let mut due = Vec::new();
            for rule in &mut kept.rules {
                let account = rule.account();
                for period in &mut rule.periods {
                    if period.last + period.seconds * 1000 <= now {
                        period.last = now;
                        due.push((
                            account.clone(),
                            rule.authority.clone(),
                            unfold(&period.extras),
                        ));
                    }
                }
            }
            due
        })
    }

    fn take_due(&self, system: &Weak<System>, is_connected: impl Fn() -> bool) -> Option<Arc<Run>> {
        let mut pending = self.pending.lock();
        let now = Instant::now();
        let at = startable(&pending).find(|at| pending[*at].due <= now)?;
        let due = &mut pending[at];
        if !is_connected() {
            due.due = now + NETWORK_PATIENCE;
            return None;
        }
        let run = Arc::new(Run {
            number: due.number,
            account: due.account.clone(),
            authority: due.authority.clone(),
            extras: due.extras.clone(),
            system: Weak::clone(system),
            has_begun: AtomicBool::new(false),
            connection: Mutex::new(None),
            context: Mutex::new(None),
        });
        due.run = Some((Arc::clone(&run), self::now()));
        Some(run)
    }

    fn wait(&self) {
        let pending = self.pending.lock();
        let now = Instant::now();
        let next = startable(&pending)
            .map(|at| pending[at].due.saturating_duration_since(now))
            .min();
        match next.into_iter().chain(self.next_period()).min() {
            Some(next) => drop(self.changed.wait_timeout(pending, next)),
            None => drop(self.changed.wait(pending)),
        }
    }
}

impl Run {
    fn cancel(&self) {
        if let Some((adapter, context)) = self.context.lock().take()
            && let Err(error) = adapter.cancel_sync(&Some(context))
        {
            tracing::debug!(%error, "sync is over already");
        }
        self.leave();
    }

    fn leave(&self) {
        self.context.lock().take();
        let connection = self.connection.lock().take();
        if let (Some(connection), Some(system)) = (connection, self.system.upgrade()) {
            system.unbind_from_service(&connection);
        }
    }

    fn finish(&self, has_failed: bool) {
        if let Some(system) = self.system.upgrade() {
            system.syncs.finish(self, has_failed);
        }
        self.leave();
    }
}

struct Connection(Arc<Run>);

impl IServiceConnection for Connection {
    fn connected(
        &self,
        _: Caller,
        _: Option<ComponentName>,
        service: Option<Binder>,
        _: Option<Binder>,
        is_dead: bool,
    ) -> Result<()> {
        let run = &self.0;
        let Some(service) = service.filter(|_| !is_dead) else {
            run.finish(true);
            return Ok(());
        };
        if run.has_begun.swap(true, Ordering::Relaxed) {
            return Ok(());
        }
        let adapter = ISyncAdapterProxy(service);
        let context = Binder::new(ISyncContextServer(Context(Arc::clone(run))));
        *run.context.lock() = Some((adapter.clone(), context.clone()));
        adapter.start_sync(
            &Some(context),
            &Some(run.authority.clone()),
            &Some(run.account.clone()),
            &Some(run.extras.clone()),
        )
    }
}

struct Context(Arc<Run>);

impl ISyncContext for Context {
    fn send_heartbeat(&self, _: Caller) -> Result<()> {
        Ok(())
    }

    fn on_finished(&self, _: Caller, result: Option<SyncResult>) -> Result<()> {
        let has_failed = result.is_some_and(|result| result.has_passing_failure());
        self.0.finish(has_failed);
        Ok(())
    }
}

impl System {
    pub(crate) fn serve_syncs(self: &Arc<Self>) -> io::Result<()> {
        let syncs = Arc::clone(&self.syncs);
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                loop {
                    let Some(alive) = system.upgrade() else {
                        return;
                    };
                    for (account, authority, extras) in syncs.take_periods() {
                        alive.request_sync(Some(&account), Some(&authority), &extras);
                    }
                    let is_connected = || alive.connectivity.lock().network().is_some();
                    while let Some(run) = syncs.take_due(&system, is_connected) {
                        alive.sync(&run);
                    }
                    drop(alive);
                    syncs.wait();
                }
            })
            .map(drop)
    }

    fn sync(self: &Arc<Self>, run: &Arc<Run>) {
        let kind = run.account.kind.as_deref();
        let adapters = self.sync_adapters();
        let adapter = adapters.into_iter().find(|(_, adapter)| {
            adapter.account_kind.as_deref() == kind
                && adapter.authority.as_deref() == Some(&run.authority)
        });
        let Some((component, _)) = adapter else {
            return self.syncs.finish(run, false);
        };
        let connection = Binder::new(IServiceConnectionServer(Connection(Arc::clone(run))));
        *run.connection.lock() = Some(connection.clone());
        let mut intent = Intent::new(SYNC_ADAPTER);
        intent.component = Some(component);
        let caller = Caller {
            process: Self::PROCESS,
            user: ANY_USER_GRANT,
        };
        let bound = self.bind_to_service(caller, Wanted::new(intent), connection, CREATES);
        if !matches!(bound, Ok(true)) {
            tracing::warn!(?run, ?bound, "no service syncs");
            self.syncs.finish(run, false);
        }
        self.syncs.tell(ACTIVE_CHANGED);
    }

    pub(crate) fn sync_adapters(&self) -> Vec<(ComponentName, SyncAdapterType)> {
        let packages = self.packages.lock();
        let of_app = |app: &Arc<crate::packages::Installed>| {
            let duties = app.duties().iter();
            let adapters = duties.filter_map(|duty| match &duty.work {
                Work::SyncAdapter(adapter) => {
                    let component = ComponentName {
                        package: app.name().to_owned(),
                        class: duty.class.clone(),
                    };
                    Some((component, adapter.clone()))
                }
                Work::Authenticator(_) => None,
            });
            Vec::from_iter(adapters)
        };
        packages.all().flat_map(of_app).collect()
    }

    fn may_sync(&self, account: &Account, adapter: &SyncAdapterType) -> i32 {
        let authority = adapter.authority.as_deref().unwrap_or_default();
        match self.syncs.look(account, authority).is_possible {
            UNKNOWN if adapter.is_always_syncable => POSSIBLE,
            known => known,
        }
    }

    pub(crate) fn request_sync(
        self: &Arc<Self>,
        account: Option<&Account>,
        authority: Option<&str>,
        extras: &Bundle,
    ) {
        let accounts = self.accounts.all();
        let ignores_settings = is_set(extras, IS_WISHED) || is_set(extras, IGNORES_SETTINGS);
        for (_, adapter) in self.sync_adapters() {
            let own = adapter.authority.as_deref().unwrap_or_default();
            if authority.is_some_and(|authority| authority != own) {
                continue;
            }
            let of_kind = accounts.iter().filter(|known| {
                known.kind == adapter.account_kind && account.is_none_or(|wanted| wanted == *known)
            });
            for account in of_kind {
                let extras = match self.may_sync(account, &adapter) {
                    NEVER => continue,
                    UNKNOWN => Bundle::new().with(IS_FIRST, Variant::Bool(true)),
                    _ => {
                        let is_on = self.syncs.kept.lock().is_on;
                        let is_automatic = is_on && self.syncs.look(account, own).is_automatic;
                        if !is_automatic && !ignores_settings {
                            continue;
                        }
                        extras.clone()
                    }
                };
                self.syncs.add(self.next_identity(), account, own, extras);
            }
        }
    }

    pub(crate) fn sync_new_account(self: &Arc<Self>, account: &Account) {
        self.request_sync(Some(account), None, &Bundle::new());
    }

    pub(crate) fn sync_local_change(self: &Arc<Self>, authority: &str) {
        let extras = Bundle::new().with(UPLOADS_ONLY, Variant::Bool(true));
        let uploads = self
            .sync_adapters()
            .into_iter()
            .any(|(_, adapter)| adapter.uploads && adapter.authority.as_deref() == Some(authority));
        if uploads {
            self.request_sync(None, Some(authority), &extras);
        }
    }

    pub(crate) fn forget_syncs(&self, account: &Account) {
        self.syncs.cancel(|known, _| known == account);
        self.syncs
            .change(|kept| kept.rules.retain(|rule| !rule.is_of(account)));
    }

    pub(crate) fn cancel_syncs(&self, account: Option<&Account>, authority: Option<&str>) {
        self.syncs.cancel(|known, of| {
            account.is_none_or(|account| account == known)
                && authority.is_none_or(|authority| authority == of)
        });
    }

    pub(crate) fn is_synced_automatically(&self, account: &Account, authority: &str) -> bool {
        self.syncs.look(account, authority).is_automatic
    }

    pub(crate) fn sync_automatically(
        self: &Arc<Self>,
        account: &Account,
        authority: &str,
        is_automatic: bool,
    ) {
        let was = self.syncs.rule(account, authority, |rule| {
            std::mem::replace(&mut rule.is_automatic, is_automatic)
        });
        if was == is_automatic {
            return;
        }
        match is_automatic {
            true => self.request_sync(Some(account), Some(authority), &Bundle::new()),
            false => self.cancel_syncs(Some(account), Some(authority)),
        }
        self.syncs.tell(SETTINGS_CHANGED);
    }

    pub(crate) fn syncable(&self, account: &Account, authority: &str) -> i32 {
        let adapters = self.sync_adapters();
        let adapter = adapters.into_iter().find(|(_, adapter)| {
            adapter.account_kind == account.kind && adapter.authority.as_deref() == Some(authority)
        });
        match adapter {
            Some((_, adapter)) => self.may_sync(account, &adapter),
            None => self.syncs.look(account, authority).is_possible,
        }
    }

    pub(crate) fn let_sync(self: &Arc<Self>, account: &Account, authority: &str, chosen: i32) {
        let chosen = chosen.clamp(UNKNOWN, POSSIBLE);
        let was = self.syncs.rule(account, authority, |rule| {
            std::mem::replace(&mut rule.is_possible, chosen)
        });
        if was == chosen {
            return;
        }
        match chosen {
            NEVER => self.cancel_syncs(Some(account), Some(authority)),
            POSSIBLE => self.request_sync(Some(account), Some(authority), &Bundle::new()),
            _ => {}
        }
        self.syncs.tell(SETTINGS_CHANGED);
    }

    pub(crate) fn sync_again_and_again(
        &self,
        account: &Account,
        authority: &str,
        extras: &Bundle,
        seconds: i64,
    ) {
        let (extras, seconds) = (flat(extras), seconds.max(LEAST_PERIOD));
        self.syncs.rule(account, authority, |rule| {
            let mut periods = rule.periods.iter_mut();
            match periods.find(|period| period.extras == extras) {
                Some(period) => period.seconds = seconds,
                None => rule.periods.push(Period {
                    extras,
                    seconds,
                    last: now(),
                }),
            }
        });
        let _pending = self.syncs.pending.lock();
        self.syncs.changed.notify_all();
    }

    pub(crate) fn no_longer_sync(&self, account: &Account, authority: &str, extras: &Bundle) {
        let extras = flat(extras);
        self.syncs.rule(account, authority, |rule| {
            rule.periods.retain(|period| period.extras != extras);
        });
    }

    pub(crate) fn periodic_syncs(&self, account: &Account, authority: &str) -> Vec<PeriodicSync> {
        let rule = self.syncs.look(account, authority);
        let periods = rule.periods.iter().map(|period| PeriodicSync {
            account: Some(account.clone()),
            authority: Some(authority.to_owned()),
            extras: Some(unfold(&period.extras)),
            period: period.seconds,
            flexibility: 0,
        });
        periods.collect()
    }

    pub(crate) fn are_syncs_on(&self) -> bool {
        self.syncs.kept.lock().is_on
    }

    pub(crate) fn turn_syncs(self: &Arc<Self>, is_on: bool) {
        let was = self
            .syncs
            .change(|kept| std::mem::replace(&mut kept.is_on, is_on));
        if was != is_on {
            match is_on {
                true => self.request_sync(None, None, &Bundle::new()),
                false => self.cancel_syncs(None, None),
            }
            self.syncs.tell(SETTINGS_CHANGED);
        }
    }

    pub(crate) fn current_syncs(&self) -> Vec<SyncInfo> {
        let pending = self.syncs.pending.lock();
        let running = pending.iter().filter_map(|known| {
            let (_, began_at) = known.run.as_ref()?;
            Some(SyncInfo {
                number: known.number,
                account: Some(known.account.clone()),
                authority: Some(known.authority.clone()),
                began_at: *began_at,
            })
        });
        running.collect()
    }

    pub(crate) fn is_sync_waiting(&self, account: &Account, authority: &str) -> bool {
        let pending = self.syncs.pending.lock();
        pending.iter().any(|known| {
            known.run.is_none() && known.account == *account && known.authority == authority
        })
    }

    pub(crate) fn watch_syncs(&self, mask: i32, observer: Binder) {
        let mut observers = self.syncs.observers.lock();
        observers.push((mask, ISyncStatusObserverProxy(observer)));
    }

    pub(crate) fn no_longer_watch_syncs(&self, observer: &Binder) {
        let mut observers = self.syncs.observers.lock();
        observers.retain(|(_, known)| known.0 != *observer);
    }
}
