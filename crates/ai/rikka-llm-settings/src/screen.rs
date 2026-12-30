use rikka_llm_accounts::{AccountId, Llm};

use crate::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Account(AccountId),
    Endpoint,
}

impl Choice {
    pub(crate) fn screen(self) -> Screen {
        match self {
            Choice::Account(id) => Screen::Account(id),
            Choice::Endpoint => Screen::NewEndpoint,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Screen {
    #[default]
    Overview,
    Add,
    NewEndpoint,
    Account(AccountId),
}

impl Screen {
    pub(crate) fn turn(self) -> usize {
        match self {
            Screen::Overview => 0,
            Screen::Add => 1,
            Screen::NewEndpoint => 2,
            Screen::Account(_) => 3,
        }
    }

    pub(crate) fn above(self, depth: usize) -> Screen {
        match (self, depth) {
            (Screen::NewEndpoint, 1) => Screen::Add,
            _ => Screen::Overview,
        }
    }

    pub(crate) fn trail(self, llm: &Llm) -> Vec<Label> {
        match self {
            Screen::Overview => Vec::new(),
            Screen::Add => vec![tr!("llm-settings.add")],
            Screen::NewEndpoint => {
                vec![tr!("llm-settings.add"), tr!("llm-settings.endpoint.label")]
            }
            Screen::Account(id) => llm
                .account(id)
                .map(|account| Label::from(account.label()))
                .into_iter()
                .collect(),
        }
    }
}
