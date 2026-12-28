use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Exception, Result, Writer};
use rikka_android_interfaces::android::accounts::{IAccountManager, IAccountManagerResponseProxy};
use rikka_android_types::{
    Account, AuthenticatorDescription, Bundle, Intent, JavaClass as _, Notification, UserHandle,
    Variant,
};
use rikka_sync::Mutex;
use serde::{Deserialize, Serialize};

use crate::System;
use crate::authenticators::{
    ACCOUNT_NAME, ACCOUNT_TYPE, Asking, BAD_ARGUMENTS, INTENT, INVALID_RESPONSE, Outcome, Reply,
    TOKEN, YES, chosen,
};
use crate::packages::ANY_USER_GRANT;

const ACCOUNTS: &str = "accounts";
const CALLER_PACKAGE: &str = "androidPackageName";
const CALLER_USER: &str = "callerUid";
const CALLER_PROCESS: &str = "callerPid";
const NOTIFY_ON_FAILURE: &str = "notifyOnAuthFailure";
const FAILURE_MESSAGE: &str = "authFailedMessage";
const TOKEN_LABEL: &str = "authTokenLabelKey";
const NOTIFICATION_TITLE: &str = "android.title";
const NOTIFICATION_TEXT: &str = "android.text";
const NOTIFICATION_TAG: &str = "android.accounts";

const ACCOUNTS_CHANGED: &str = "android.accounts.LOGIN_ACCOUNTS_CHANGED";
const VISIBLE_ACCOUNTS_CHANGED: &str = "android.accounts.action.VISIBLE_ACCOUNTS_CHANGED";
const ACCOUNT_REMOVED: &str = "android.accounts.action.ACCOUNT_REMOVED";

const GET_ACCOUNTS: &str = "android.permission.GET_ACCOUNTS";
const GET_ACCOUNTS_PRIVILEGED: &str = "android.permission.GET_ACCOUNTS_PRIVILEGED";
const ACCOUNT_MANAGER: &str = "android.permission.ACCOUNT_MANAGER";
const OLD_WAYS_UNTIL: i32 = 26;

const VISIBLE: i32 = 1;
const LET_BE_VISIBLE: i32 = 2;
const HIDDEN: i32 = 3;
const NOT_LET_BE_VISIBLE: i32 = 4;
const FOR_ALL_OF_OLD: &str = "android:accounts:key_legacy_visible";
const FOR_ALL_OTHERS: &str = "android:accounts:key_legacy_not_visible";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Known {
    name: String,
    kind: String,
    password: Option<String>,
    #[serde(default)]
    data: BTreeMap<String, String>,
    #[serde(default)]
    tokens: BTreeMap<String, String>,
    #[serde(default)]
    visibility: BTreeMap<String, i32>,
    #[serde(default)]
    let_use: BTreeSet<(String, String)>,
    #[serde(default)]
    previous_name: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Accounts {
    file: PathBuf,
    known: Mutex<Vec<Known>>,
}

impl Known {
    fn account(&self) -> Account {
        Account::new(&self.name, &self.kind)
    }

    fn is(&self, account: &Account) -> bool {
        Some(&self.name) == account.name.as_ref() && Some(&self.kind) == account.kind.as_ref()
    }
}

impl Accounts {
    pub(crate) fn load(file: PathBuf) -> crate::Result<Self> {
        let known = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        let known = Mutex::new(known);
        Ok(Self { file, known })
    }

    fn save(&self, known: &[Known]) {
        let saved = serde_json::to_vec(known)
            .map_err(io::Error::other)
            .and_then(|bytes| rikka_fs::Replace::new(&self.file).private().write(bytes));
        if let Err(error) = saved {
            tracing::error!(%error, "failed to keep accounts");
        }
    }

    fn look<T>(&self, account: &Account, look: impl FnOnce(&Known) -> T) -> Option<T> {
        let known = self.known.lock();
        known.iter().find(|known| known.is(account)).map(look)
    }

    fn change<T>(&self, account: &Account, change: impl FnOnce(&mut Known) -> T) -> Option<T> {
        let mut known = self.known.lock();
        let changed = known.iter_mut().find(|known| known.is(account)).map(change);
        if changed.is_some() {
            self.save(&known);
        }
        changed
    }

    pub(crate) fn all(&self) -> Vec<Account> {
        self.known.lock().iter().map(Known::account).collect()
    }

    pub(crate) fn has(&self, account: &Account) -> bool {
        self.look(account, |_| ()).is_some()
    }
}

fn refused(why: &str) -> rikka_android_binder::Error {
    rikka_android_binder::Error::exception(Exception::Security, why)
}

fn missing(what: &str) -> rikka_android_binder::Error {
    rikka_android_binder::Error::exception(Exception::IllegalArgument, what)
}

fn accounts_bundle(accounts: &[Account]) -> Bundle {
    let accounts: Vec<_> = accounts
        .iter()
        .map(|account| Variant::parcelable(Account::NAME, account))
        .collect();
    Bundle::new().with(ACCOUNTS, Variant::Parcelables(accounts))
}

impl System {
    fn is_keeper(&self, user: u32, kind: &str) -> bool {
        if user <= ANY_USER_GRANT {
            return true;
        }
        let Some(keeper) = self.authenticator(kind) else {
            return false;
        };
        let packages = self.packages.lock();
        let Some(keeper) = packages.get(&keeper.component.package) else {
            return false;
        };
        packages
            .of_user(user)
            .any(|app| app.user() == keeper.user() || app.has_signer_of(keeper))
    }

    fn demand_keeper(&self, caller: Caller, account: Option<Account>) -> Result<Account> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let kind = account.kind.as_deref().unwrap_or_default();
        match self.is_keeper(caller.user, kind) {
            true => Ok(account),
            false => Err(refused("accounts of this type belong to another app")),
        }
    }

    fn visibility(&self, known: &Known, package: &str) -> i32 {
        let Ok(app) = self.installed(package) else {
            return HIDDEN;
        };
        let keeper = self.authenticator(&known.kind);
        let keeper = keeper.and_then(|keeper| self.installed(&keeper.component.package).ok());
        if keeper
            .as_ref()
            .is_some_and(|keeper| keeper.user() == app.user())
        {
            return VISIBLE;
        }
        if let Some(chosen) = known.visibility.get(package) {
            return *chosen;
        }
        let is_kin = keeper.is_some_and(|keeper| keeper.has_signer_of(&app));
        let is_old = app.application.target_sdk < OLD_WAYS_UNTIL;
        let sees_all = is_kin
            || is_old && app.is_granted(GET_ACCOUNTS)
            || app.is_granted(GET_ACCOUNTS_PRIVILEGED);
        let (rule, usual) = match sees_all {
            true => (FOR_ALL_OF_OLD, VISIBLE),
            false => (FOR_ALL_OTHERS, NOT_LET_BE_VISIBLE),
        };
        known.visibility.get(rule).copied().unwrap_or(usual)
    }

    fn accounts_for(&self, package: &str, kind: Option<&str>, with_hidden: bool) -> Vec<Account> {
        let known = self.accounts.known.lock().clone();
        let is_shown = |known: &&Known| match self.visibility(known, package) {
            VISIBLE | LET_BE_VISIBLE => true,
            NOT_LET_BE_VISIBLE => with_hidden,
            _ => false,
        };
        known
            .iter()
            .filter(|known| kind.is_none_or(|kind| known.kind == kind))
            .filter(is_shown)
            .map(Known::account)
            .collect()
    }

    fn own_package(&self, caller: Caller, claimed: Option<String>) -> Result<String> {
        let packages = self.packages.lock();
        let mut own = packages.of_user(caller.user);
        let found = own.find(|app| claimed.as_deref().is_none_or(|name| app.name() == name));
        match (found, claimed) {
            (Some(app), _) => Ok(app.name().to_owned()),
            (None, Some(claimed)) if caller.user <= ANY_USER_GRANT => Ok(claimed),
            _ => Err(refused("package belongs to another app")),
        }
    }

    fn accounts_changed(self: &Arc<Self>, account: &Account, action: Option<&str>) {
        let system = Caller {
            process: Self::PROCESS,
            user: ANY_USER_GRANT,
        };
        self.broadcast(system, &Intent::new(ACCOUNTS_CHANGED), None, None);
        for action in [Some(VISIBLE_ACCOUNTS_CHANGED), action]
            .into_iter()
            .flatten()
        {
            let mut intent = Intent::new(action);
            intent.extras = Some(chosen(account));
            self.broadcast(system, &intent, None, None);
        }
    }

    pub(crate) fn let_see(self: &Arc<Self>, account: &Account, package: &str) {
        let visibility =
            |known: &mut Known| known.visibility.insert(package.to_owned(), LET_BE_VISIBLE);
        self.accounts.change(account, visibility);
        self.accounts_changed(account, None);
    }

    fn add_account(
        self: &Arc<Self>,
        account: &Account,
        password: Option<String>,
        data: Option<Bundle>,
        visibility: BTreeMap<String, i32>,
    ) -> bool {
        let (Some(name), Some(kind)) = (account.name.clone(), account.kind.clone()) else {
            return false;
        };
        let data = data.and_then(|data| data.values().ok()).unwrap_or_default();
        let texts = data.into_iter().filter_map(|(name, value)| match value {
            Variant::Text(text) => Some((name, text)),
            _ => None,
        });
        {
            let mut known = self.accounts.known.lock();
            if known.iter().any(|known| known.is(account)) {
                return false;
            }
            known.push(Known {
                name,
                kind,
                password,
                data: texts.collect(),
                visibility,
                ..Known::default()
            });
            self.accounts.save(&known);
        }
        self.accounts_changed(account, None);
        self.sync_new_account(account);
        true
    }

    fn remove_account(self: &Arc<Self>, account: &Account) -> bool {
        let is_gone = {
            let mut known = self.accounts.known.lock();
            let before = known.len();
            known.retain(|known| !known.is(account));
            self.accounts.save(&known);
            known.len() < before
        };
        if is_gone {
            self.forget_syncs(account);
            self.accounts_changed(account, Some(ACCOUNT_REMOVED));
        }
        is_gone
    }

    pub(crate) fn forget_accounts_without_app(self: &Arc<Self>) {
        let lost = self.accounts.all().into_iter().filter(|account| {
            let kind = account.kind.as_deref().unwrap_or_default();
            self.authenticator(kind).is_none()
        });
        for account in Vec::from_iter(lost) {
            self.remove_account(&account);
        }
    }

    fn rename_account(self: &Arc<Self>, account: &Account, name: &str) -> Option<Account> {
        let renamed = Account::new(name, account.kind.clone().unwrap_or_default());
        if self.accounts.has(&renamed) {
            return None;
        }
        self.accounts.change(account, |known| {
            known.previous_name = Some(std::mem::replace(&mut known.name, name.to_owned()));
        })?;
        self.accounts_changed(&renamed, None);
        Some(renamed)
    }

    fn may_use_account(
        &self,
        account: &Account,
        token_kind: &str,
        package: &str,
        user: u32,
    ) -> bool {
        let kind = account.kind.as_deref().unwrap_or_default();
        if self.is_keeper(user, kind) || self.is_permitted(ACCOUNT_MANAGER, user) {
            return true;
        }
        let use_ = (package.to_owned(), token_kind.to_owned());
        let is_let = |known: &Known| known.let_use.contains(&use_);
        self.accounts.look(account, is_let) == Some(true)
    }

    fn ask_for_use(&self, account: &Account, token_kind: &str, package: &str, user: u32) -> bool {
        let question = rikka_android_session::Question::Account {
            app: self.label_of(package).unwrap_or_else(|| package.to_owned()),
            icon: self.icon_file(package),
            account: account.name.clone().unwrap_or_default(),
        };
        let over = self.handle_of(user);
        if self.desk.ask(&question, over.as_deref()).is_empty() {
            return false;
        }
        self.accounts.change(account, |known| {
            let use_ = (package.to_owned(), token_kind.to_owned());
            known.let_use.insert(use_);
        });
        true
    }

    fn tell_of_sign_in(
        self: &Arc<Self>,
        account: &Account,
        message: Option<String>,
        intent: Intent,
    ) {
        let kind = account.kind.as_deref().unwrap_or_default();
        let Some(keeper) = self.authenticator(kind) else {
            return;
        };
        let package = keeper.component.package;
        let Ok(user) = self.installed(&package).map(|app| app.user()) else {
            return;
        };
        let title = Variant::Text(account.name.clone().unwrap_or_default());
        let mut extras = Bundle::new().with(NOTIFICATION_TITLE, title);
        if let Some(message) = message {
            extras = extras.with(NOTIFICATION_TEXT, Variant::Text(message));
        }
        let notification = Notification {
            content: self.pending_activity(&package, user, intent),
            extras,
            ..Notification::default()
        };
        let tag = Some(NOTIFICATION_TAG.to_owned());
        self.notify(&package, tag, 0, &notification);
    }

    fn token_received(
        &self,
        account: &Account,
        token_kind: &str,
        has_own_tokens: bool,
        result: &Bundle,
    ) -> std::result::Result<(), &'static str> {
        let Some(token) = result.text(TOKEN) else {
            return Ok(());
        };
        let (name, kind) = (result.text(ACCOUNT_NAME), result.text(ACCOUNT_TYPE));
        let (Some(name), Some(kind)) = (name, kind) else {
            return Err("the type and name should not be empty");
        };
        if Some(&kind) != account.kind.as_ref() {
            return Err("incorrect account type");
        }
        if !has_own_tokens {
            self.accounts.change(&Account::new(name, kind), |known| {
                known.tokens.insert(token_kind.to_owned(), token)
            });
        }
        Ok(())
    }
}

struct Search {
    kind: Option<String>,
    features: Vec<String>,
    package: String,
    with_hidden: bool,
}

pub(crate) struct AccountManager(pub(crate) Arc<System>);

impl AccountManager {
    fn answer_at_once(response: Option<Binder>, result: Bundle) -> Result<()> {
        match response {
            Some(response) => IAccountManagerResponseProxy(response).on_result(&Some(result)),
            None => Ok(()),
        }
    }

    fn turn_down(response: Option<Binder>, code: i32, why: &str) -> Result<()> {
        match response {
            Some(response) => {
                IAccountManagerResponseProxy(response).on_error(&code, &Some(why.to_owned()))
            }
            None => Ok(()),
        }
    }

    fn with_caller(caller: Caller, options: Option<Bundle>) -> Option<Bundle> {
        let options = options.unwrap_or_default();
        Some(
            options
                .with(CALLER_USER, Variant::Int(caller.user as i32))
                .with(CALLER_PROCESS, Variant::Int(caller.process)),
        )
    }

    fn find_with_features(
        &self,
        caller: Caller,
        response: Option<Binder>,
        search: Search,
        answer: impl Fn(Vec<Account>) -> Bundle + Send + Sync + 'static,
    ) -> Result<()> {
        let Search {
            kind,
            features,
            package,
            with_hidden,
        } = search;
        let kind = kind.ok_or_else(|| missing("accountType is null"))?;
        let accounts = self.0.accounts_for(&package, Some(&kind), with_hidden);
        if features.is_empty() || accounts.is_empty() {
            return Self::answer_at_once(response, answer(accounts));
        }
        self.0.ask_each_for_features(
            Asking::new(caller, kind, response.into()),
            accounts,
            features,
            answer,
        );
        Ok(())
    }
}

impl IAccountManager for AccountManager {
    fn get_password(&self, caller: Caller, account: Option<Account>) -> Result<Option<String>> {
        let account = self.0.demand_keeper(caller, account)?;
        let password = |known: &Known| known.password.clone();
        Ok(self.0.accounts.look(&account, password).flatten())
    }

    fn get_user_data(
        &self,
        caller: Caller,
        account: Option<Account>,
        key: Option<String>,
    ) -> Result<Option<String>> {
        let account = self.0.demand_keeper(caller, account)?;
        let key = key.ok_or_else(|| missing("key is null"))?;
        let data = |known: &Known| known.data.get(&key).cloned();
        Ok(self.0.accounts.look(&account, data).flatten())
    }

    fn get_authenticator_types(&self, _: Caller, _: i32) -> Result<Vec<AuthenticatorDescription>> {
        let keepers = self.0.authenticators();
        Ok(keepers.into_iter().map(|keeper| keeper.about).collect())
    }

    fn get_accounts_for_package(
        &self,
        caller: Caller,
        package: Option<String>,
        _: i32,
        _: Option<String>,
    ) -> Result<Vec<Account>> {
        let accounts = self
            .0
            .accounts_for(&package.unwrap_or_default(), None, true);
        let is_own = |account: &Account| {
            let kind = account.kind.as_deref().unwrap_or_default();
            self.0.is_keeper(caller.user, kind)
        };
        Ok(accounts.into_iter().filter(is_own).collect())
    }

    fn get_accounts_by_type_for_package(
        &self,
        caller: Caller,
        kind: Option<String>,
        package: Option<String>,
        _: Option<String>,
    ) -> Result<Vec<Account>> {
        let own = self.0.own_package(caller, None)?;
        let package = package.unwrap_or_else(|| own.clone());
        let accounts = self.0.accounts_for(&package, kind.as_deref(), false);
        let is_seen = |account: &Account| {
            let kind = account.kind.as_deref().unwrap_or_default();
            package == own || self.0.is_keeper(caller.user, kind)
        };
        Ok(accounts.into_iter().filter(is_seen).collect())
    }

    fn get_accounts_as_user(
        &self,
        caller: Caller,
        kind: Option<String>,
        _: i32,
        package: Option<String>,
    ) -> Result<Vec<Account>> {
        let package = self.0.own_package(caller, package)?;
        Ok(self.0.accounts_for(&package, kind.as_deref(), false))
    }

    fn has_features(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        features: Vec<String>,
        _: i32,
        _: Option<String>,
    ) -> Result<()> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let kind = account.kind.clone().unwrap_or_default();
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into()).then(|_, result| {
                let has_all = result.bool(YES) == Some(true);
                Outcome::Done(Bundle::new().with(YES, Variant::Bool(has_all)))
            }),
            move |keeper, response| {
                keeper.has_features(response, &Some(account.clone()), &features)
            },
        );
        Ok(())
    }

    fn get_account_by_type_and_features(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        features: Vec<String>,
        package: Option<String>,
    ) -> Result<()> {
        let package = self.0.own_package(caller, package)?;
        let one = |accounts: Vec<Account>| match accounts.as_slice() {
            [only] => chosen(only),
            _ => Bundle::new(),
        };
        let search = Search {
            kind,
            features,
            package,
            with_hidden: true,
        };
        self.find_with_features(caller, response, search, one)
    }

    fn get_accounts_by_features(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        features: Vec<String>,
        package: Option<String>,
    ) -> Result<()> {
        let package = self.0.own_package(caller, package)?;
        let all = |accounts: Vec<Account>| accounts_bundle(&accounts);
        let search = Search {
            kind,
            features,
            package,
            with_hidden: false,
        };
        self.find_with_features(caller, response, search, all)
    }

    fn add_account_explicitly(
        &self,
        caller: Caller,
        account: Option<Account>,
        password: Option<String>,
        data: Option<Bundle>,
        _: Option<String>,
    ) -> Result<bool> {
        let account = self.0.demand_keeper(caller, account)?;
        let everywhere = BTreeMap::new();
        Ok(self.0.add_account(&account, password, data, everywhere))
    }

    fn add_account_explicitly_with_visibility(
        &self,
        caller: Caller,
        data: &mut rikka_android_binder::Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        use rikka_android_binder::Parcelable as _;
        let account = data.optional(Account::read)?;
        let password = data.optional_string()?;
        let extras = data.optional(Bundle::read)?;
        let mut visibility = BTreeMap::new();
        for _ in 0..data.i32()? {
            if let (Variant::Text(package), Variant::Int(chosen)) =
                (Variant::read(data)?, Variant::read(data)?)
            {
                visibility.insert(package, chosen);
            }
        }
        let account = self.0.demand_keeper(caller, account)?;
        let is_added = self.0.add_account(&account, password, extras, visibility);
        answer.bool(is_added);
        Ok(())
    }

    fn remove_account_as_user(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        waits_for_activity: bool,
        _: i32,
    ) -> Result<()> {
        let account = self.0.demand_keeper(caller, account)?;
        let (kind, removed) = (account.kind.clone().unwrap_or_default(), account.clone());
        let asking = Asking::new(caller, kind, response.into())
            .waits_for_activity(waits_for_activity)
            .then(move |system, result| {
                if result.bool(YES) == Some(true) && result.get(INTENT).is_none() {
                    system.remove_account(&removed);
                }
                Outcome::Done(result)
            });
        self.0.ask_authenticator(asking, move |keeper, response| {
            keeper.get_account_removal_allowed(response, &Some(account.clone()))
        });
        Ok(())
    }

    fn remove_account_explicitly(&self, caller: Caller, account: Option<Account>) -> Result<bool> {
        let account = self.0.demand_keeper(caller, account)?;
        Ok(self.0.remove_account(&account))
    }

    fn invalidate_auth_token(
        &self,
        _: Caller,
        kind: Option<String>,
        token: Option<String>,
    ) -> Result<()> {
        let (Some(kind), Some(token)) = (kind, token) else {
            return Ok(());
        };
        let mut known = self.0.accounts.known.lock();
        for known in known.iter_mut().filter(|known| known.kind == kind) {
            known.tokens.retain(|_, other| *other != token);
        }
        self.0.accounts.save(&known);
        Ok(())
    }

    fn peek_auth_token(
        &self,
        caller: Caller,
        account: Option<Account>,
        token_kind: Option<String>,
    ) -> Result<Option<String>> {
        let account = self.0.demand_keeper(caller, account)?;
        let token = |known: &Known| known.tokens.get(token_kind.as_deref()?).cloned();
        Ok(self.0.accounts.look(&account, token).flatten())
    }

    fn set_auth_token(
        &self,
        caller: Caller,
        account: Option<Account>,
        token_kind: Option<String>,
        token: Option<String>,
    ) -> Result<()> {
        let account = self.0.demand_keeper(caller, account)?;
        let token_kind = token_kind.ok_or_else(|| missing("authTokenType is null"))?;
        self.0.accounts.change(&account, |known| match token {
            Some(token) => known.tokens.insert(token_kind, token),
            None => known.tokens.remove(&token_kind),
        });
        Ok(())
    }

    fn set_password(
        &self,
        caller: Caller,
        account: Option<Account>,
        password: Option<String>,
    ) -> Result<()> {
        let account = self.0.demand_keeper(caller, account)?;
        let changed = self.0.accounts.change(&account, |known| {
            known.tokens.clear();
            std::mem::replace(&mut known.password, password.clone()) != password
        });
        if changed == Some(true) {
            self.0.accounts_changed(&account, None);
        }
        Ok(())
    }

    fn clear_password(&self, caller: Caller, account: Option<Account>) -> Result<()> {
        self.set_password(caller, account, None)
    }

    fn set_user_data(
        &self,
        caller: Caller,
        account: Option<Account>,
        key: Option<String>,
        value: Option<String>,
    ) -> Result<()> {
        let account = self.0.demand_keeper(caller, account)?;
        let key = key.ok_or_else(|| missing("key is null"))?;
        self.0.accounts.change(&account, |known| match value {
            Some(value) => known.data.insert(key, value),
            None => known.data.remove(&key),
        });
        Ok(())
    }

    fn get_auth_token(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        token_kind: Option<String>,
        notifies: bool,
        waits_for_activity: bool,
        options: Option<Bundle>,
    ) -> Result<()> {
        let (Some(account), Some(token_kind)) = (account, token_kind) else {
            return Self::turn_down(response, BAD_ARGUMENTS, "account or its token is null");
        };
        let claimed = options
            .as_ref()
            .and_then(|options| options.text(CALLER_PACKAGE));
        let package = self.0.own_package(caller, claimed)?;
        let kind = account.kind.clone().unwrap_or_default();
        let has_own_tokens = self
            .0
            .authenticator(&kind)
            .is_some_and(|keeper| keeper.about.has_own_tokens);
        let may_use = has_own_tokens
            || self
                .0
                .may_use_account(&account, &token_kind, &package, caller.user);
        let kept = |known: &Known| known.tokens.get(&token_kind).cloned();
        let kept = self.0.accounts.look(&account, kept).flatten();
        if let Some(token) = kept.filter(|_| !has_own_tokens && may_use) {
            let result = chosen(&account).with(TOKEN, Variant::Text(token));
            return Self::answer_at_once(response, result);
        }
        let mut options = Self::with_caller(caller, options)
            .unwrap_or_default()
            .with(CALLER_PACKAGE, Variant::Text(package.clone()));
        if notifies {
            options = options.with(NOTIFY_ON_FAILURE, Variant::Bool(true));
        }
        let (of_account, wanted) = (account.clone(), token_kind.clone());
        let receive = move |system: &Arc<System>, result: Bundle| {
            let is_answer = result.get(TOKEN).is_some();
            if is_answer
                && !may_use
                && !system.ask_for_use(&of_account, &wanted, &package, caller.user)
            {
                return Outcome::Canceled;
            }
            if let Err(why) = system.token_received(&of_account, &wanted, has_own_tokens, &result) {
                return Outcome::Failed(INVALID_RESPONSE, why.to_owned());
            }
            if let Some(intent) = result
                .parcelable::<Intent>(INTENT)
                .filter(|_| notifies && !has_own_tokens)
            {
                system.tell_of_sign_in(&of_account, result.text(FAILURE_MESSAGE), intent);
            }
            Outcome::Done(result)
        };
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into())
                .waits_for_activity(waits_for_activity)
                .then(receive),
            move |keeper, response| {
                keeper.get_auth_token(
                    response,
                    &Some(account.clone()),
                    &Some(token_kind.clone()),
                    &Some(options.clone()),
                )
            },
        );
        Ok(())
    }

    fn add_account(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        token_kind: Option<String>,
        features: Vec<String>,
        waits_for_activity: bool,
        options: Option<Bundle>,
    ) -> Result<()> {
        let kind = kind.ok_or_else(|| missing("accountType is null"))?;
        let options = Self::with_caller(caller, options);
        self.0.ask_for_new_account(
            Asking::new(caller, kind, response.into()).waits_for_activity(waits_for_activity),
            token_kind,
            features,
            options,
        );
        Ok(())
    }

    fn add_account_as_user(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        token_kind: Option<String>,
        features: Vec<String>,
        waits_for_activity: bool,
        options: Option<Bundle>,
        _: i32,
    ) -> Result<()> {
        self.add_account(
            caller,
            response,
            kind,
            token_kind,
            features,
            waits_for_activity,
            options,
        )
    }

    fn update_credentials(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        token_kind: Option<String>,
        waits_for_activity: bool,
        options: Option<Bundle>,
    ) -> Result<()> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let kind = account.kind.clone().unwrap_or_default();
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into()).waits_for_activity(waits_for_activity),
            move |keeper, response| {
                let account = Some(account.clone());
                keeper.update_credentials(response, &account, &token_kind, &options)
            },
        );
        Ok(())
    }

    fn edit_properties(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        waits_for_activity: bool,
    ) -> Result<()> {
        let kind = kind.ok_or_else(|| missing("accountType is null"))?;
        self.0.ask_authenticator(
            Asking::new(caller, kind.clone(), response.into())
                .waits_for_activity(waits_for_activity),
            move |keeper, response| keeper.edit_properties(response, &Some(kind.clone())),
        );
        Ok(())
    }

    fn confirm_credentials_as_user(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        options: Option<Bundle>,
        waits_for_activity: bool,
        _: i32,
    ) -> Result<()> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let kind = account.kind.clone().unwrap_or_default();
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into()).waits_for_activity(waits_for_activity),
            move |keeper, response| {
                keeper.confirm_credentials(response, &Some(account.clone()), &options)
            },
        );
        Ok(())
    }

    fn account_authenticated(&self, caller: Caller, account: Option<Account>) -> Result<bool> {
        let account = self.0.demand_keeper(caller, account)?;
        Ok(self.0.accounts.has(&account))
    }

    fn get_auth_token_label(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        token_kind: Option<String>,
    ) -> Result<()> {
        let kind = kind.ok_or_else(|| missing("accountType is null"))?;
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into()).then(|_, result| {
                let label = result.text(TOKEN_LABEL).unwrap_or_default();
                Outcome::Done(Bundle::new().with(TOKEN_LABEL, Variant::Text(label)))
            }),
            move |keeper, response| keeper.get_auth_token_label(response, &token_kind),
        );
        Ok(())
    }

    fn rename_account(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        name: Option<String>,
    ) -> Result<()> {
        let account = self.0.demand_keeper(caller, account)?;
        let name = name.ok_or_else(|| missing("name is null"))?;
        let renamed = self.0.rename_account(&account, &name);
        Self::answer_at_once(response, chosen(&renamed.unwrap_or(account)))
    }

    fn get_previous_name(&self, _: Caller, account: Option<Account>) -> Result<Option<String>> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let previous = |known: &Known| known.previous_name.clone();
        Ok(self.0.accounts.look(&account, previous).flatten())
    }

    fn start_add_account_session(
        &self,
        caller: Caller,
        response: Option<Binder>,
        kind: Option<String>,
        token_kind: Option<String>,
        features: Vec<String>,
        waits_for_activity: bool,
        options: Option<Bundle>,
    ) -> Result<()> {
        let kind = kind.ok_or_else(|| missing("accountType is null"))?;
        let options = Self::with_caller(caller, options);
        self.0.ask_authenticator(
            Asking::new(caller, kind.clone(), response.into())
                .waits_for_activity(waits_for_activity),
            move |keeper, response| {
                let kind = Some(kind.clone());
                keeper.start_add_account_session(response, &kind, &token_kind, &features, &options)
            },
        );
        Ok(())
    }

    fn start_update_credentials_session(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        token_kind: Option<String>,
        waits_for_activity: bool,
        options: Option<Bundle>,
    ) -> Result<()> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let kind = account.kind.clone().unwrap_or_default();
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into()).waits_for_activity(waits_for_activity),
            move |keeper, response| {
                let account = Some(account.clone());
                keeper.start_update_credentials_session(response, &account, &token_kind, &options)
            },
        );
        Ok(())
    }

    fn finish_session_as_user(
        &self,
        caller: Caller,
        response: Option<Binder>,
        session: Option<Bundle>,
        waits_for_activity: bool,
        options: Option<Bundle>,
        _: i32,
    ) -> Result<()> {
        let kind = session
            .as_ref()
            .and_then(|session| session.text(ACCOUNT_TYPE));
        let Some(kind) = kind else {
            return Self::turn_down(response, BAD_ARGUMENTS, "session is of no type");
        };
        let added = Self::with_caller(caller, options).and_then(|options| options.values().ok());
        let session = added
            .into_iter()
            .flatten()
            .fold(session.unwrap_or_default(), |session, (name, value)| {
                session.with(name, value)
            });
        self.0.ask_authenticator(
            Asking::new(caller, kind.clone(), response.into())
                .waits_for_activity(waits_for_activity),
            move |keeper, response| {
                keeper.finish_session(response, &Some(kind.clone()), &Some(session.clone()))
            },
        );
        Ok(())
    }

    fn some_user_has_account(&self, _: Caller, account: Option<Account>) -> Result<bool> {
        Ok(account.is_some_and(|account| self.0.accounts.has(&account)))
    }

    fn is_credentials_update_suggested(
        &self,
        caller: Caller,
        response: Option<Binder>,
        account: Option<Account>,
        status: Option<String>,
    ) -> Result<()> {
        let account = account.ok_or_else(|| missing("account is null"))?;
        let kind = account.kind.clone().unwrap_or_default();
        self.0.ask_authenticator(
            Asking::new(caller, kind, response.into()),
            move |keeper, response| {
                let account = Some(account.clone());
                keeper.is_credentials_update_suggested(response, &account, &status)
            },
        );
        Ok(())
    }

    fn get_packages_and_visibility_for_account(
        &self,
        caller: Caller,
        data: &mut rikka_android_binder::Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        use rikka_android_binder::Parcelable as _;
        let account = data.optional(Account::read)?;
        let account = self.0.demand_keeper(caller, account)?;
        let chosen = |known: &Known| known.visibility.clone();
        let chosen = self.0.accounts.look(&account, chosen).unwrap_or_default();
        answer.i32(chosen.len() as i32);
        for (package, visibility) in chosen {
            Variant::Text(package).write(answer);
            Variant::Int(visibility).write(answer);
        }
        Ok(())
    }

    fn set_account_visibility(
        &self,
        caller: Caller,
        account: Option<Account>,
        package: Option<String>,
        visibility: i32,
    ) -> Result<bool> {
        let account = self.0.demand_keeper(caller, account)?;
        let package = package.ok_or_else(|| missing("packageName is null"))?;
        let changed = self.0.accounts.change(&account, |known| {
            known.visibility.insert(package, visibility) != Some(visibility)
        });
        if changed == Some(true) {
            self.0.accounts_changed(&account, None);
        }
        Ok(changed.is_some())
    }

    fn get_account_visibility(
        &self,
        caller: Caller,
        account: Option<Account>,
        package: Option<String>,
    ) -> Result<i32> {
        let account = self.0.demand_keeper(caller, account)?;
        let package = package.ok_or_else(|| missing("packageName is null"))?;
        let known = self.0.accounts.look(&account, Known::clone);
        Ok(known.map_or(HIDDEN, |known| self.0.visibility(&known, &package)))
    }

    fn get_accounts_and_visibility_for_package(
        &self,
        caller: Caller,
        data: &mut rikka_android_binder::Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let package = data.optional_string()?.unwrap_or_default();
        let kind = data.optional_string()?;
        let known = self.0.accounts.known.lock().clone();
        let own: Vec<_> = known
            .iter()
            .filter(|known| kind.as_ref().is_none_or(|kind| known.kind == *kind))
            .filter(|known| self.0.is_keeper(caller.user, &known.kind))
            .collect();
        answer.i32(own.len() as i32);
        for known in own {
            Variant::parcelable(Account::NAME, &known.account()).write(answer);
            Variant::Int(self.0.visibility(known, &package)).write(answer);
        }
        Ok(())
    }

    fn has_account_access(
        &self,
        _: Caller,
        account: Option<Account>,
        package: Option<String>,
        _: Option<UserHandle>,
    ) -> Result<bool> {
        let (Some(account), Some(package)) = (account, package) else {
            return Ok(false);
        };
        let known = self.0.accounts.look(&account, Known::clone);
        let visibility = known.map(|known| self.0.visibility(&known, &package));
        Ok(matches!(visibility, Some(VISIBLE | LET_BE_VISIBLE)))
    }
}

impl From<Option<Binder>> for Reply {
    fn from(response: Option<Binder>) -> Self {
        match response {
            Some(response) => Self::App(IAccountManagerResponseProxy(response)),
            None => Self::Nobody,
        }
    }
}
