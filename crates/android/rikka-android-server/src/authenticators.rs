use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::accounts::{
    IAccountAuthenticatorProxy, IAccountAuthenticatorResponse, IAccountAuthenticatorResponseServer,
    IAccountManagerResponseProxy,
};
use rikka_android_interfaces::android::app::{IServiceConnection, IServiceConnectionServer};
use rikka_android_package::Work;
use rikka_android_types::{
    Account, AuthenticatorDescription, Bundle, ComponentName, Intent, Variant,
};
use rikka_sync::Mutex;

use crate::System;
use crate::activity_task_manager::{Beginning, NEW_TASK};
use crate::packages::ANY_USER_GRANT;
use crate::running_services::{CREATES, Wanted};
use crate::signing::Capability;

pub(crate) const ACCOUNT_NAME: &str = "authAccount";
pub(crate) const ACCOUNT_TYPE: &str = "accountType";
pub(crate) const TOKEN: &str = "authtoken";
pub(crate) const INTENT: &str = "intent";
pub(crate) const YES: &str = "booleanResult";
const ERROR_CODE: &str = "errorCode";
const ERROR_MESSAGE: &str = "errorMessage";
const AUTHENTICATOR: &str = "android.accounts.AccountAuthenticator";

const REMOTE_FAILURE: i32 = 1;
const CANCELED: i32 = 4;
pub(crate) const INVALID_RESPONSE: i32 = 5;
pub(crate) const BAD_ARGUMENTS: i32 = 7;

#[derive(Clone, Debug)]
pub(crate) struct Authenticator {
    pub(crate) component: ComponentName,
    pub(crate) about: AuthenticatorDescription,
}

pub(crate) enum Reply {
    Nobody,
    App(IAccountManagerResponseProxy),
    Own(Box<dyn FnOnce(Option<Bundle>) + Send>),
}

pub(crate) enum Outcome {
    Done(Bundle),
    Again,
    Canceled,
    Failed(i32, String),
}

type Then = Box<dyn Fn(&Arc<System>, Bundle) -> Outcome + Send + Sync>;
type Ask = Box<dyn Fn(&IAccountAuthenticatorProxy, &Option<Binder>) -> Result<()> + Send + Sync>;

pub(crate) struct Asking {
    caller: Caller,
    kind: String,
    reply: Reply,
    waits_for_activity: bool,
    then: Then,
}

impl Asking {
    pub(crate) fn new(caller: Caller, kind: String, reply: Reply) -> Self {
        Self {
            caller,
            kind,
            waits_for_activity: matches!(reply, Reply::Own(_)),
            reply,
            then: Box::new(|_, result| Outcome::Done(result)),
        }
    }

    pub(crate) fn waits_for_activity(mut self, waits: bool) -> Self {
        self.waits_for_activity = waits;
        self
    }

    pub(crate) fn then(
        mut self,
        then: impl Fn(&Arc<System>, Bundle) -> Outcome + Send + Sync + 'static,
    ) -> Self {
        self.then = Box::new(then);
        self
    }
}

struct Exchange {
    system: Weak<System>,
    package: String,
    reply: Mutex<Reply>,
    waits_for_activity: bool,
    then: Then,
    ask: Ask,
    has_begun: AtomicBool,
    keeper: Mutex<Option<IAccountAuthenticatorProxy>>,
    connection: Mutex<Option<Binder>>,
}

impl Exchange {
    fn close(&self) -> Reply {
        let connection = self.connection.lock().take();
        if let (Some(connection), Some(system)) = (connection, self.system.upgrade()) {
            system.unbind_from_service(&connection);
        }
        std::mem::replace(&mut *self.reply.lock(), Reply::Nobody)
    }

    fn fail(&self, code: i32, why: &str) {
        tracing::info!(package = self.package, code, why, "account was not used");
        match self.close() {
            Reply::Nobody => {}
            Reply::App(reply) => tell(reply.on_error(&code, &Some(why.to_owned()))),
            Reply::Own(reply) => reply(None),
        }
    }

    fn ask(self: &Arc<Self>) {
        let keeper = self.keeper.lock().clone();
        let Some(keeper) = keeper else {
            return;
        };
        let response = IAccountAuthenticatorResponseServer(Response(Arc::clone(self)));
        if (self.ask)(&keeper, &Some(Binder::new(response))).is_err() {
            self.fail(REMOTE_FAILURE, "remote exception");
        }
    }

    fn receive(self: &Arc<Self>, system: &Arc<System>, result: Bundle) {
        let intent = result.parcelable::<Intent>(INTENT);
        let is_safe = intent
            .as_ref()
            .is_none_or(|intent| system.is_of_same_signer(intent, &self.package));
        if !is_safe {
            return self.fail(INVALID_RESPONSE, "invalid intent in bundle returned");
        }
        let result = match (self.then)(system, result) {
            Outcome::Done(result) => result,
            Outcome::Again => return self.ask(),
            Outcome::Canceled => return self.fail(CANCELED, "canceled"),
            Outcome::Failed(code, why) => return self.fail(code, &why),
        };
        if let Some(code) = result
            .int(ERROR_CODE)
            .filter(|code| *code > 0 && intent.is_none())
        {
            let why = result.text(ERROR_MESSAGE).unwrap_or_default();
            return self.fail(code, &why);
        }
        if let Some(intent) = intent.filter(|_| self.waits_for_activity) {
            let reply = self.reply.lock();
            match &*reply {
                Reply::App(reply) => tell(reply.on_result(&Some(result))),
                Reply::Own(_) => {
                    drop(reply);
                    self.begin(system, intent);
                }
                Reply::Nobody => {}
            }
            return;
        }
        match self.close() {
            Reply::Nobody => {}
            Reply::App(reply) => tell(reply.on_result(&Some(result))),
            Reply::Own(reply) => reply(Some(result)),
        }
    }

    fn begin(&self, system: &Arc<System>, mut intent: Intent) {
        intent.flags |= NEW_TASK;
        let user = system.installed(&self.package).map(|app| app.user());
        let begun = system.start_activity(Beginning {
            intent,
            mime_type: None,
            caller: user.ok().map(|user| Caller {
                process: System::PROCESS,
                user,
            }),
            result_to: None,
        });
        if let Err(error) = begun {
            tracing::warn!(%error, "failed to open sign-in");
            self.fail(REMOTE_FAILURE, "activity did not start");
        }
    }
}

fn tell(told: Result<()>) {
    if let Err(error) = told {
        tracing::debug!(%error, "nobody waits for the account any more");
    }
}

struct Connection(Arc<Exchange>);

impl IServiceConnection for Connection {
    fn connected(
        &self,
        _: Caller,
        _: Option<ComponentName>,
        service: Option<Binder>,
        _: Option<Binder>,
        is_dead: bool,
    ) -> Result<()> {
        let Some(service) = service.filter(|_| !is_dead) else {
            self.0.fail(REMOTE_FAILURE, "disconnected");
            return Ok(());
        };
        *self.0.keeper.lock() = Some(IAccountAuthenticatorProxy(service));
        if !self.0.has_begun.swap(true, Ordering::Relaxed) {
            self.0.ask();
        }
        Ok(())
    }
}

struct Response(Arc<Exchange>);

impl IAccountAuthenticatorResponse for Response {
    fn on_result(&self, _: Caller, result: Option<Bundle>) -> Result<()> {
        let (Some(result), Some(system)) = (result, self.0.system.upgrade()) else {
            self.0.fail(INVALID_RESPONSE, "null bundle returned");
            return Ok(());
        };
        let exchange = Arc::clone(&self.0);
        system.in_background(move |system| exchange.receive(system, result));
        Ok(())
    }

    fn on_request_continued(&self, _: Caller) -> Result<()> {
        Ok(())
    }

    fn on_error(&self, _: Caller, code: i32, why: Option<String>) -> Result<()> {
        self.0.fail(code, &why.unwrap_or_default());
        Ok(())
    }
}

impl System {
    pub(crate) fn authenticators(&self) -> Vec<Authenticator> {
        let packages = self.packages.lock();
        let mut found: Vec<Authenticator> = Vec::new();
        for app in packages.all() {
            for duty in app.duties() {
                let Work::Authenticator(about) = &duty.work else {
                    continue;
                };
                let is_new = !found.iter().any(|known| known.about.kind == about.kind);
                if is_new && about.kind.is_some() {
                    found.push(Authenticator {
                        component: ComponentName {
                            package: app.name().to_owned(),
                            class: duty.class.clone(),
                        },
                        about: about.clone(),
                    });
                }
            }
        }
        found
    }

    pub(crate) fn authenticator(&self, kind: &str) -> Option<Authenticator> {
        let mut all = self.authenticators().into_iter();
        all.find(|keeper| keeper.about.kind.as_deref() == Some(kind))
    }

    fn is_of_same_signer(&self, intent: &Intent, package: &str) -> bool {
        let found = self.activities_for(intent, None);
        let target = found.first().and_then(|info| {
            let item = &info.component.item;
            self.installed(item.package_name.as_deref()?).ok()
        });
        let own = self.installed(package).ok();
        own.zip(target)
            .is_some_and(|(own, target)| own.is_kin_of(&target, Capability::Account))
    }

    pub(crate) fn ask_authenticator(
        self: &Arc<Self>,
        asking: Asking,
        ask: impl Fn(&IAccountAuthenticatorProxy, &Option<Binder>) -> Result<()> + Send + Sync + 'static,
    ) {
        let keeper = self.authenticator(&asking.kind);
        let exchange = Arc::new(Exchange {
            system: Arc::downgrade(self),
            package: keeper
                .as_ref()
                .map(|keeper| keeper.component.package.clone())
                .unwrap_or_default(),
            reply: Mutex::new(asking.reply),
            waits_for_activity: asking.waits_for_activity,
            then: asking.then,
            ask: Box::new(ask),
            has_begun: AtomicBool::new(false),
            keeper: Mutex::new(None),
            connection: Mutex::new(None),
        });
        let Some(keeper) = keeper else {
            tracing::info!(kind = asking.kind, "nobody looks after such accounts");
            return exchange.fail(REMOTE_FAILURE, "bind failure");
        };
        let connection = IServiceConnectionServer(Connection(Arc::clone(&exchange)));
        let connection = Binder::new(connection);
        *exchange.connection.lock() = Some(connection.clone());
        let mut intent = Intent::new(AUTHENTICATOR);
        intent.component = Some(keeper.component);
        let caller = Caller {
            process: asking.caller.process,
            user: ANY_USER_GRANT,
        };
        let bound = self.bind_to_service(caller, Wanted::new(intent), connection, CREATES);
        if !matches!(bound, Ok(true)) {
            exchange.fail(REMOTE_FAILURE, "bind failure");
        }
    }

    pub(crate) fn ask_for_new_account(
        self: &Arc<Self>,
        asking: Asking,
        token_kind: Option<String>,
        features: Vec<String>,
        options: Option<Bundle>,
    ) {
        let kind = Some(asking.kind.clone());
        self.ask_authenticator(asking, move |keeper, response| {
            keeper.add_account(response, &kind, &token_kind, &features, &options)
        });
    }

    pub(crate) fn ask_each_for_features(
        self: &Arc<Self>,
        asking: Asking,
        accounts: Vec<Account>,
        features: Vec<String>,
        answer: impl Fn(Vec<Account>) -> Bundle + Send + Sync + 'static,
    ) {
        let found: Arc<Mutex<Vec<bool>>> = Arc::default();
        let (asked, of_answer) = (Arc::clone(&found), accounts.clone());
        let asking = asking.then(move |_, result| {
            let mut found = found.lock();
            found.push(result.bool(YES) == Some(true));
            if found.len() < of_answer.len() {
                return Outcome::Again;
            }
            let with_all = of_answer
                .iter()
                .zip(&*found)
                .filter(|(_, has_all)| **has_all);
            Outcome::Done(answer(
                with_all.map(|(account, _)| account.clone()).collect(),
            ))
        });
        self.ask_authenticator(asking, move |keeper, response| {
            let account = accounts.get(asked.lock().len()).cloned();
            keeper.has_features(response, &account, &features)
        });
    }
}

pub(crate) fn account_in(result: &Bundle) -> Option<Account> {
    Some(Account::new(
        result.text(ACCOUNT_NAME)?,
        result.text(ACCOUNT_TYPE)?,
    ))
}

pub(crate) fn chosen(account: &Account) -> Bundle {
    let text = |text: &Option<String>| Variant::Text(text.clone().unwrap_or_default());
    Bundle::new()
        .with(ACCOUNT_NAME, text(&account.name))
        .with(ACCOUNT_TYPE, text(&account.kind))
}
