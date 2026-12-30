use std::ops::Range;

use rikka_llm::{Effort, ModelInfo};

use crate::account::Account;
use crate::account_id::AccountId;
use crate::brand::Brand;
use crate::llm::Llm;
use crate::selection::Selection;

#[derive(Clone, Debug)]
pub struct ModelOption {
    account: AccountId,
    id: String,
    name: String,
    efforts: Vec<Effort>,
    nearest: Option<Effort>,
}

impl ModelOption {
    fn new(account: &Account, model: &ModelInfo, effort: Effort) -> ModelOption {
        ModelOption {
            account: account.id(),
            id: model.id().to_owned(),
            name: model.name().to_owned(),
            efforts: model.efforts().to_vec(),
            nearest: model.nearest_effort(effort),
        }
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn efforts(&self) -> &[Effort] {
        &self.efforts
    }

    #[must_use]
    pub fn nearest_effort(&self) -> Option<Effort> {
        self.nearest
    }
}

#[derive(Clone, Debug)]
pub struct ModelGroup {
    account: AccountId,
    label: String,
    brand: Option<Brand>,
    models: Range<usize>,
}

impl ModelGroup {
    #[must_use]
    pub fn account(&self) -> AccountId {
        self.account
    }

    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    #[must_use]
    pub fn brand(&self) -> Option<Brand> {
        self.brand
    }

    #[must_use]
    pub fn models(&self) -> Range<usize> {
        self.models.clone()
    }
}

#[derive(Clone, Debug, Default)]
pub struct ModelOptions {
    options: Vec<ModelOption>,
    groups: Vec<ModelGroup>,
    selected: Option<(ModelOption, Option<Brand>)>,
    effort: Effort,
}

impl ModelOptions {
    #[must_use]
    pub fn new(llm: &Llm, selection: Option<&Selection>) -> ModelOptions {
        let effort = selection.map_or_else(|| llm.effort(), Selection::effort);
        let mut options = Vec::new();
        let mut groups = Vec::new();
        for account in llm.ready() {
            let first = options.len();
            options.extend(
                account
                    .shown_models()
                    .map(|model| ModelOption::new(account, model, effort)),
            );
            if options.len() > first {
                groups.push(ModelGroup {
                    account: account.id(),
                    label: account.label().to_owned(),
                    brand: account.brand(),
                    models: first..options.len(),
                });
            }
        }

        let chosen = match selection {
            Some(selection) => llm
                .account(selection.account())
                .map(|account| (account, selection.model())),
            None => llm
                .selected_account()
                .map(|account| (account, account.model())),
        };
        let selected =
            chosen
                .filter(|(account, _)| account.is_ready())
                .and_then(|(account, id)| {
                    let model = account.find_model(id)?;
                    Some((ModelOption::new(account, model, effort), account.brand()))
                });

        ModelOptions {
            options,
            groups,
            selected,
            effort,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.options.is_empty()
    }

    #[must_use]
    pub fn options(&self) -> &[ModelOption] {
        &self.options
    }

    #[must_use]
    pub fn groups(&self) -> &[ModelGroup] {
        &self.groups
    }

    #[must_use]
    pub fn selected(&self) -> Option<&ModelOption> {
        self.selected.as_ref().map(|(option, _)| option)
    }

    #[must_use]
    pub fn selected_index(&self) -> Option<usize> {
        let selected = self.selected()?;
        self.options
            .iter()
            .position(|option| option.account == selected.account && option.id == selected.id)
    }

    #[must_use]
    pub fn selected_group(&self) -> Option<usize> {
        self.group_of(self.selected()?.account)
    }

    #[must_use]
    pub fn selected_brand(&self) -> Option<Brand> {
        self.selected.as_ref()?.1
    }

    #[must_use]
    pub fn group_of(&self, account: AccountId) -> Option<usize> {
        self.groups
            .iter()
            .position(|group| group.account == account)
    }

    #[must_use]
    pub fn selection_at(&self, at: usize) -> Option<Selection> {
        let option = self.options.get(at)?;
        Some(Selection::new(
            option.account,
            &option.id,
            option.nearest.unwrap_or(self.effort),
        ))
    }
}
