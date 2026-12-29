use std::sync::Arc;

use rikka_android_binder::Caller;
use rikka_android_session::{Choice, Purpose, Question};
use rikka_android_types::{Account, Bundle, Intent, Variant};

use crate::System;
use crate::activities::ResultTo;
use crate::authenticators::{Asking, Authenticator, Reply, account_in, chosen};

const CHOOSER: &str = "android.accounts.ChooseTypeAndAccountActivity";
const NEW_ACCOUNT: &str = "android.settings.ADD_ACCOUNT_SETTINGS";
const ACCOUNTS: &str = "allowableAccounts";
const KINDS: &str = "allowableAccountTypes";
const KINDS_OF_NEW: &str = "account_types";
const FEATURES: &str = "addAccountRequiredFeatures";
const OPTIONS: &str = "addAccountOptions";
const TOKEN_KIND: &str = "authTokenType";
const RESULT_OK: i32 = -1;
const RESULT_CANCELED: i32 = 0;

#[derive(Clone, Debug, Default)]
pub(crate) struct AccountWish {
    only: Option<Vec<Account>>,
    kinds: Vec<String>,
    features: Vec<String>,
    token_kind: Option<String>,
    options: Option<Bundle>,
    is_new: bool,
}

impl AccountWish {
    pub(crate) fn of(intent: &Intent) -> Option<Self> {
        let component = intent.component.as_ref();
        let is_choice = component.is_some_and(|component| component.class == CHOOSER);
        let is_new = intent.action.as_deref() == Some(NEW_ACCOUNT);
        if !is_choice && !is_new {
            return None;
        }
        let nothing = Bundle::new();
        let extras = intent.extras.as_ref().unwrap_or(&nothing);
        let texts = |name| extras.texts(name).unwrap_or_default();
        let only = extras.list(ACCOUNTS).map(|accounts| {
            let accounts = accounts
                .iter()
                .filter_map(Variant::as_parcelable::<Account>);
            accounts.collect()
        });
        Some(Self {
            only,
            kinds: texts(if is_new { KINDS_OF_NEW } else { KINDS }),
            features: texts(FEATURES),
            token_kind: extras.text(TOKEN_KIND),
            options: match extras.get(OPTIONS) {
                Some(Variant::Bundle(options)) => Some(options.clone()),
                _ => None,
            },
            is_new,
        })
    }

    fn is_of_kind(&self, kind: Option<&String>) -> bool {
        self.kinds.is_empty() || kind.is_some_and(|kind| self.kinds.contains(kind))
    }
}

impl System {
    pub(crate) fn choose_account(
        self: &Arc<Self>,
        wish: AccountWish,
        caller: Caller,
        to: Option<ResultTo>,
    ) {
        self.in_background(move |system| system.offer_accounts(&wish, caller, to));
    }

    fn icon_of_kind(&self, keepers: &[Authenticator], kind: Option<&String>) -> Choice {
        let keeper = keepers
            .iter()
            .find(|keeper| keeper.about.kind.as_ref() == kind);
        let package = keeper.map(|keeper| keeper.component.package.as_str());
        let label = keeper.and_then(|keeper| {
            let device = self.device.lock().clone();
            let packages = self.packages.lock();
            let app = packages.get(&keeper.component.package)?;
            app.text(keeper.about.label, &device)
                .or_else(|| app.label(&device))
        });
        Choice::NewAccount {
            label: label.or_else(|| kind.cloned()).unwrap_or_default(),
            icon: package.and_then(|package| self.icon_file(package)),
        }
    }

    fn offer_accounts(self: &Arc<Self>, wish: &AccountWish, caller: Caller, to: Option<ResultTo>) {
        let keepers = self.authenticators();
        let accounts: Vec<_> = match wish.is_new {
            true => Vec::new(),
            false => self
                .accounts
                .all()
                .into_iter()
                .filter(|account| wish.is_of_kind(account.kind.as_ref()))
                .filter(|account| wish.only.as_ref().is_none_or(|only| only.contains(account)))
                .collect(),
        };
        let kinds: Vec<_> = keepers
            .iter()
            .map(|keeper| keeper.about.kind.clone())
            .filter(|kind| wish.is_of_kind(kind.as_ref()))
            .collect();
        let known = accounts.iter().map(|account| {
            let icon = match self.icon_of_kind(&keepers, account.kind.as_ref()) {
                Choice::NewAccount { icon, .. } => icon,
                _ => None,
            };
            Choice::Account {
                name: account.name.clone().unwrap_or_default(),
                icon,
            }
        });
        let new = kinds
            .iter()
            .map(|kind| self.icon_of_kind(&keepers, kind.as_ref()));
        let choices: Vec<_> = known.chain(new).collect();
        let picked = match choices.len() {
            0 => None,
            1 if wish.is_new || accounts.is_empty() => Some(0),
            _ => {
                let question = Question::Choice {
                    purpose: Purpose::Account,
                    choices,
                };
                let over = self.handle_of(caller.user);
                self.desk.ask(&question, over.as_deref()).first().copied()
            }
        };
        let to = to.filter(|to| to.request >= 0);
        let Some(picked) = picked else {
            return to
                .into_iter()
                .for_each(|to| self.give_result(to, RESULT_CANCELED, None));
        };
        if let Some(account) = accounts.get(picked) {
            return self.account_chosen(Some(account), caller, to);
        }
        let Some(kind) = kinds.get(picked - accounts.len()).cloned().flatten() else {
            return;
        };
        let system = Arc::downgrade(self);
        let reply = Reply::Own(Box::new(move |result| {
            if let Some(system) = system.upgrade() {
                let account = result.as_ref().and_then(account_in);
                system.account_chosen(account.as_ref(), caller, to);
            }
        }));
        let own = Caller {
            process: Self::PROCESS,
            user: caller.user,
        };
        self.ask_for_new_account(
            Asking::new(own, kind, reply),
            wish.token_kind.clone(),
            wish.features.clone(),
            Some(wish.options.clone().unwrap_or_default()),
        );
    }

    fn account_chosen(
        self: &Arc<Self>,
        account: Option<&Account>,
        caller: Caller,
        to: Option<ResultTo>,
    ) {
        if let (Some(account), Some(package)) = (account, self.package_of(caller.user)) {
            self.let_see(account, &package);
        }
        let Some(to) = to else {
            return;
        };
        let data = account.map(|account| Intent {
            extras: Some(chosen(account)),
            ..Intent::blank()
        });
        let result = match data {
            Some(_) => RESULT_OK,
            None => RESULT_CANCELED,
        };
        self.give_result(to, result, data);
    }
}
