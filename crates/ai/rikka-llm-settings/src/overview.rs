use std::rc::Rc;

use rikka_llm::Window;
use rikka_llm_accounts::{Account, AccountId, Brand, Reading};
use rikka_llm_brand::brand_mark;
use rikka_usage_bar::usage_glance;
use rikka_widgets::{column, row};

use crate::card;
use crate::language;
use crate::llm_settings::LlmSettings;
use crate::prelude::*;
use crate::rows::{default_mark, muted};
use crate::screen::{Choice, Screen};

const ROW: f32 = 56.0;
const GLYPH: f32 = 24.0;
const CHEVRON: f32 = 20.0;
const NONE: &str = "llm-settings.none";
const LIST: &str = "llm-settings.list";

struct AccountRow {
    id: AccountId,
    brand: Option<Brand>,
    name: String,
    detail: Label,
    is_default: bool,
    state: AccountState,
}

enum AccountState {
    Waiting,
    Modelless,
    Used(Window),
    Quiet,
}

impl AccountRow {
    fn of(settings: &LlmSettings, account: &Account) -> AccountRow {
        let id = account.id();
        let state = if settings.accounts.is_signing(id) {
            AccountState::Waiting
        } else if account.endpoint().is_some() && account.models().is_empty() {
            AccountState::Modelless
        } else {
            let windows = settings.usage.reading(id).map_or(&[][..], Reading::windows);
            Window::tightest(windows)
                .cloned()
                .map_or(AccountState::Quiet, AccountState::Used)
        };
        AccountRow {
            id,
            brand: account.brand(),
            name: account.label().to_owned(),
            detail: Label::from(card::detail(account)),
            is_default: settings.is_default(id),
            state,
        }
    }
}

pub(crate) fn view(settings: &LlmSettings) -> impl View {
    let rows: Rc<[AccountRow]> = settings
        .accounts
        .shown(&settings.llm)
        .into_iter()
        .map(|account| AccountRow::of(settings, account))
        .collect();

    column! {
        section(
            tr!("llm-settings.accounts"),
            column! {
                if rows.is_empty() {
                    motion::swap(NONE, muted(tr!("llm-settings.none")));
                } else {
                    motion::swap(LIST, accounts(settings, rows));
                }
                row! {
                    button(
                        row! {
                            icon(MaterialSymbol::ADD).extent(Length::px(16.0));
                            text(tr!("llm-settings.add")).caption();
                        }
                        .gap(Space::TIGHT)
                        .align_items(Align::Center),
                    )
                    .secondary()
                    .small()
                    .on_press(|settings: &mut LlmSettings| settings.go(Screen::Add));
                };
            }
            .gap(Space::NORMAL)
            .fill_width(),
        );
        language::view(&settings.language);
    }
    .gap(Space::ROOMY)
    .fill_width()
}

fn accounts(settings: &LlmSettings, rows: Rc<[AccountRow]>) -> impl View + use<> {
    let count = rows.len();
    let choices: Vec<Choice> = rows.iter().map(|row| Choice::Account(row.id)).collect();
    let pointed = settings.pointed(&choices);
    let (named, reached, opened, moved) = (
        Rc::clone(&rows),
        Rc::clone(&rows),
        Rc::clone(&rows),
        Rc::clone(&rows),
    );

    lazy_column(count, move |slot| account_row(&rows[slot.index]))
        .uniform(ROW)
        .lit(true)
        .selected(pointed)
        .named(move |at| hash_of(named.get(at).map(|row| row.id)))
        .on_select(move |settings: &mut LlmSettings, at: usize| {
            if let Some(row) = reached.get(at) {
                settings.point(Choice::Account(row.id));
            }
        })
        .on_activate(move |settings: &mut LlmSettings, at: usize| {
            if let Some(row) = opened.get(at) {
                settings.go(Screen::Account(row.id));
            }
        })
        .activates_on_press(true)
        .shifts_by_keys()
        .reorders(move |at| Some(Lift::new(at..at + 1, 0..=count)))
        .on_reorder(
            move |settings: &mut LlmSettings, Reordered { rows, before }: Reordered| {
                if let Some(row) = moved.get(rows.start) {
                    let before = moved.get(before).map(|row| row.id);
                    settings.llm.move_account(row.id, before);
                }
            },
        )
        .fill_width()
}

fn account_row(account: &AccountRow) -> Element {
    let state = match &account.state {
        AccountState::Waiting => Some(
            spinner()
                .extent(Length::px(16.0))
                .tooltip(tr!("llm-settings.waiting"))
                .build(),
        ),
        AccountState::Modelless => Some(
            text(tr!("llm-settings.models-none"))
                .caption()
                .color(TextColor::Warning)
                .no_wrap()
                .build(),
        ),
        AccountState::Used(window) => Some(usage_glance(window).build()),
        AccountState::Quiet => None,
    };

    container(
        row! {
            brand_mark(account.brand, &account.name, GLYPH);
            column! {
                text(account.name.clone()).label().medium().no_wrap();
                if !account.detail.is_empty() {
                    text(account.detail.clone()).caption().muted().no_wrap();
                }
            }
            .gap(Space::HAIR)
            .min_width(0.0)
            .grow(1.0);
            if account.is_default {
                default_mark();
            }
            state;
            icon(MaterialSymbol::CHEVRON_RIGHT)
                .extent(Length::px(CHEVRON))
                .color(palette().text_muted);
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center)
        .fill_width(),
    )
    .align_y(Align::Center)
    .padding(Inset::xy(Space::NORMAL, Space::NONE))
    .height(ROW)
    .fill_width()
    .build()
}
