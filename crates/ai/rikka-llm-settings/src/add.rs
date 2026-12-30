use std::rc::Rc;

use rikka_llm_accounts::{Backend, Brand, SignIn};
use rikka_llm_brand::{brand_color, brand_icon};

use crate::endpoint_form;
use crate::llm_settings::LlmSettings;
use crate::prelude::*;
use crate::screen::Choice;

pub(crate) fn view(settings: &LlmSettings) -> impl View {
    let offered = settings.accounts.offered(&settings.llm);
    let choices = offered
        .iter()
        .map(|backend| {
            let choice = list_item(backend.label()).secondary(kind(*backend));
            match Brand::of_backend(*backend) {
                Some(brand) => choice.icon(brand_icon(brand)).tint(brand_color(brand)),
                None => choice.icon(MaterialSymbol::KEY),
            }
        })
        .chain([list_item(tr!("llm-settings.endpoint.label"))
            .icon(MaterialSymbol::DNS)
            .secondary(tr!("llm-settings.kind.endpoint"))]);

    let offers: Rc<[Choice]> = offered
        .iter()
        .map(|backend| Choice::Account((*backend).into()))
        .chain([Choice::Endpoint])
        .collect();
    let reached = Rc::clone(&offers);

    card(
        list(choices)
            .selected(settings.pointed(&offers))
            .on_select(move |settings: &mut LlmSettings, at: usize| {
                if let Some(offer) = reached.get(at) {
                    settings.point(*offer);
                }
            })
            .on_activate(move |settings: &mut LlmSettings, at: usize| {
                if let Some(offer) = offers.get(at) {
                    settings.go(offer.screen());
                }
            })
            .activates_on_press(true)
            .fill_width(),
    )
}

pub(crate) fn endpoint(settings: &LlmSettings) -> impl View {
    settings
        .accounts
        .form
        .as_ref()
        .map(|form| card(endpoint_form::view(form)))
}

fn kind(backend: Backend) -> Label {
    match backend.sign_in() {
        SignIn::Key { .. } => tr!("llm-settings.kind.key"),
        SignIn::KeyOrBrowser { .. } => tr!("llm-settings.kind.either"),
        SignIn::Browser | SignIn::Code => tr!("llm-settings.kind.subscription"),
    }
}
