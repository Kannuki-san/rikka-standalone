use std::collections::BTreeMap;

use rikka_llm::Trouble;
use rikka_llm_accounts::{Account, AccountId, Backend, Llm, Step};

use crate::endpoint_form::{EndpointForm, Filled};
use crate::models::Models;
use crate::notice::warning;
use crate::prelude::*;
use crate::signing::Signing;

#[derive(Debug)]
struct SignInError {
    backend: Backend,
    trouble: Trouble,
}

#[derive(Debug)]
struct KeyField {
    typed: TextDocument,
    kept: String,
}

impl KeyField {
    fn new(kept: &str) -> KeyField {
        KeyField {
            typed: TextDocument::new(kept),
            kept: kept.to_owned(),
        }
    }

    fn show(&mut self, kept: &str) {
        self.typed.reset(kept);
        kept.clone_into(&mut self.kept);
    }

    fn follow(&mut self, kept: &str) {
        if self.kept != kept && self.typed.text() == self.kept {
            self.show(kept);
        }
    }

    fn commit(&mut self, backend: Backend, llm: &mut Llm) {
        let typed = self.typed.text();
        if typed != self.kept {
            llm.set_api_key(backend.into(), &typed);
            self.kept = typed;
        }
    }
}

#[derive(Debug)]
pub(crate) struct Accounts {
    keys: BTreeMap<Backend, KeyField>,
    reveal: Option<Backend>,
    signing: Option<Signing>,
    pub(super) models: Models,
    pub(super) form: Option<EndpointForm>,
    started: u64,
    error: Option<SignInError>,
}

impl Accounts {
    pub(crate) fn new(llm: &Llm) -> Accounts {
        Accounts {
            keys: fields(llm),
            reveal: None,
            signing: None,
            models: Models::new(),
            form: None,
            started: 0,
            error: None,
        }
    }

    pub(crate) fn reread(&mut self, llm: &Llm) {
        self.keys = fields(llm);
    }

    pub(crate) fn follow(&mut self, llm: &Llm) {
        for (backend, field) in &mut self.keys {
            field.follow(stored_key(*backend, llm));
        }
    }

    pub(crate) fn error(&self) -> Option<Banner> {
        let error = self.error.as_ref()?;
        let message = tr!(
            "llm-settings.failed",
            provider = error.backend.label(),
            reason = error.trouble.reason()
        );
        Some(warning(message, &error.trouble))
    }

    pub(crate) fn key(&self, backend: Backend) -> Option<&TextDocument> {
        self.keys.get(&backend).map(|field| &field.typed)
    }

    pub(crate) fn is_revealed(&self, backend: Backend) -> bool {
        self.reveal == Some(backend)
    }

    pub(crate) fn toggle_reveal(&mut self, backend: Backend) {
        self.reveal = match self.is_revealed(backend) {
            true => None,
            false => Some(backend),
        };
    }

    pub(crate) fn signing(&self, id: AccountId) -> Option<&Signing> {
        self.signing
            .as_ref()
            .filter(|signing| AccountId::from(signing.backend()) == id)
    }

    pub(crate) fn is_signing(&self, id: AccountId) -> bool {
        self.signing(id).is_some()
    }

    pub(crate) fn begin(&mut self, backend: Backend) {
        motion::reshape();
        if let Some(running) = &self.signing {
            running.stop();
        }
        self.error = None;
        self.started += 1;
        self.signing = Some(Signing::start(backend, self.started));
    }

    pub(crate) fn stop(&self) {
        if let Some(signing) = &self.signing {
            signing.stop();
        }
    }

    pub(crate) fn write_endpoint(&mut self) {
        self.form = Some(EndpointForm::new());
    }

    pub(crate) fn edit_endpoint(&mut self, id: AccountId, llm: &Llm) {
        motion::reshape();
        if let Some(account) = llm.account(id) {
            self.form = Some(EndpointForm::editing(account));
        }
    }

    pub(crate) fn close_form(&mut self) {
        motion::reshape();
        self.form = None;
    }

    pub(crate) fn save_form(&mut self, llm: &mut Llm) -> Option<AccountId> {
        motion::reshape();
        let form = self.form.as_mut()?;
        let Filled {
            name,
            endpoint,
            credentials,
        } = form.filled()?;
        let editing = form.edits();
        self.form = None;
        Some(match editing {
            Some(id) => {
                llm.edit_endpoint(id, &name, endpoint, credentials);
                self.models.forget(id);
                id
            }
            None => llm.add_endpoint(&name, endpoint, credentials),
        })
    }

    pub(crate) fn leave(&mut self, id: AccountId, llm: &mut Llm) {
        match id.backend() {
            Some(backend) => {
                llm.clear_credential(backend);
                self.show_kept_key(backend, llm);
            }
            None => {
                self.models.forget(id);
                llm.remove_endpoint(id);
            }
        }
    }

    pub(crate) fn sign_in_step(&mut self, nth: u64, step: Step, llm: &mut Llm) {
        motion::reshape();
        if self.signing.as_ref().is_none_or(|signing| !signing.is(nth)) {
            return;
        }
        match step {
            Step::Prompt(_, prompt) => {
                if let Some(signing) = self.signing.as_mut() {
                    signing.prompted(prompt);
                }
            }
            Step::Done(backend, credential) => {
                self.signing = None;
                llm.set_credential(backend, credential);
                self.show_kept_key(backend, llm);
            }
            Step::Failed(backend, trouble) => {
                self.signing = None;
                self.error = Some(SignInError { backend, trouble });
            }
        }
    }

    pub(crate) fn commit(&mut self, backend: Backend, llm: &mut Llm) {
        motion::reshape();
        if let Some(field) = self.keys.get_mut(&backend) {
            field.commit(backend, llm);
        }
    }

    pub(crate) fn put_away(&mut self, llm: &mut Llm) {
        for (backend, field) in &mut self.keys {
            field.commit(*backend, llm);
        }
        self.error = None;
        self.reveal = None;
        self.form = None;
        self.models.close();
    }

    pub(crate) fn shown<'a>(&self, llm: &'a Llm) -> Vec<&'a Account> {
        llm.accounts()
            .iter()
            .filter(|account| self.lists(account))
            .collect()
    }

    pub(crate) fn offered(&self, llm: &Llm) -> Vec<Backend> {
        llm.accounts()
            .iter()
            .filter(|account| !self.lists(account))
            .filter_map(Account::backend)
            .collect()
    }

    fn lists(&self, account: &Account) -> bool {
        account.endpoint().is_some() || account.is_ready() || self.is_signing(account.id())
    }

    fn show_kept_key(&mut self, backend: Backend, llm: &Llm) {
        if let Some(field) = self.keys.get_mut(&backend) {
            field.show(stored_key(backend, llm));
        }
    }
}

fn fields(llm: &Llm) -> BTreeMap<Backend, KeyField> {
    Backend::all()
        .filter(|backend| !backend.is_subscription())
        .map(|backend| (backend, KeyField::new(stored_key(backend, llm))))
        .collect()
}

fn stored_key(backend: Backend, llm: &Llm) -> &str {
    llm.account(backend.into())
        .map(Account::stored_key)
        .unwrap_or_default()
}
