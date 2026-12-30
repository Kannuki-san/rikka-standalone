use std::collections::HashMap;
use std::sync::Arc;

use nixpkgs_search::{Cancel, Package, Result};
use rikka_app::prelude::*;

use crate::cancel_guard::CancelGuard;
use crate::listing::{Row, Rows};
use crate::stock::{Item, Stock};

#[derive(Debug)]
pub(super) struct Search {
    query: TextDocument,
    scope: Option<Arc<str>>,
    stock: Stock,
    found: Rows,
    landed: String,
    everything: Option<Rows>,
    looked_up_attributes: Vec<String>,
    looked_up: bool,
    described: Vec<Arc<Package>>,
    described_at: HashMap<String, usize>,
    describing: CancelGuard,
}

impl Search {
    pub(super) fn new() -> Self {
        Self {
            query: TextDocument::new(""),
            scope: None,
            stock: Stock::default(),
            found: Rows::default(),
            landed: String::new(),
            everything: None,
            looked_up_attributes: Vec::new(),
            looked_up: false,
            described: Vec::new(),
            described_at: HashMap::new(),
            describing: CancelGuard::default(),
        }
    }

    pub(super) fn query(&self) -> &TextDocument {
        &self.query
    }

    pub(super) fn query_text(&self) -> Option<String> {
        let text = self.query.text();
        (!text.trim().is_empty()).then_some(text)
    }

    pub(super) fn scope(&self) -> Option<&Arc<str>> {
        self.scope.as_ref()
    }

    pub(super) fn set_scope(&mut self, scope: Option<Arc<str>>) {
        self.scope = scope;
        self.everything = None;
    }

    pub(super) fn stock(&self) -> &Stock {
        &self.stock
    }

    pub(super) fn found(&self) -> &Rows {
        &self.found
    }

    pub(super) fn landed(&self) -> &str {
        &self.landed
    }

    pub(super) fn show_all(&mut self, stock: &Stock) {
        let scope = self.scope.as_ref();
        let everything = self
            .everything
            .get_or_insert_with(|| rows(stock.everything(scope)));
        self.found = Arc::clone(everything);
        self.stock = stock.clone();
        self.landed.clear();
    }

    pub(super) fn reset(&mut self) {
        self.restocked();
        self.stock = Stock::default();
        self.found = Rows::default();
        self.landed.clear();
    }

    pub(super) fn restocked(&mut self) {
        self.everything = None;
    }

    pub(super) fn set_found(&mut self, landed: String, stock: Stock, found: Rows) {
        self.landed = landed;
        self.stock = stock;
        self.found = found;
    }

    pub(super) fn looked_up(&self) -> bool {
        self.looked_up
    }

    pub(super) fn describe(&mut self, listed: Vec<String>) -> Option<Cancel> {
        if listed.is_empty() || listed == self.looked_up_attributes {
            return None;
        }
        self.looked_up_attributes = listed;
        Some(self.describing.renew())
    }

    pub(super) fn described(&mut self, described: Result<Vec<Package>>) -> Result<()> {
        self.looked_up = true;
        match described {
            Ok(packages) => {
                self.described = packages.into_iter().map(Arc::new).collect();
                self.described_at.clear();
                for (at, found) in self.described.iter().enumerate() {
                    self.described_at
                        .entry(found.attribute.clone())
                        .or_insert(at);
                }
                Ok(())
            }
            Err(error) => {
                self.looked_up_attributes.clear();
                Err(error)
            }
        }
    }

    pub(super) fn described_attributes(&self) -> Vec<String> {
        self.described
            .iter()
            .map(|found| found.attribute.clone())
            .collect()
    }

    pub(super) fn description(&self, attribute: &str) -> Option<&Arc<Package>> {
        self.described.get(*self.described_at.get(attribute)?)
    }
}

pub(super) fn found(stock: &Stock, text: &str, scope: Option<&Arc<str>>) -> Rows {
    rows(stock.search(text, scope))
}

fn rows(items: Vec<Item>) -> Rows {
    Arc::new(items.into_iter().map(Row::Stocked).collect())
}
