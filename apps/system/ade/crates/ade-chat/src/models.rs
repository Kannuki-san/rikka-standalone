use std::rc::Rc;

use rikka_llm::Effort;
use rikka_llm_accounts::{
    AccountId, Llm, ModelGroup, ModelOption, ModelOptions, Selection, effort_label,
};
use rikka_llm_brand::{brand_color, brand_icon, brand_mark};

use crate::chat::Chat;
use crate::prelude::*;
use rikka_ui::text::TextRun;
use rikka_widgets::{column, row};

const TRIGGER: &str = "chat-model";
const LEAST: f32 = 96.0;
const PANEL: &str = "chat-model-panel";

const SIZE: ControlSize = ControlSize::Small;
const PROVIDERS: f32 = 36.0;
const PROVIDER_ROW: f32 = 30.0;
const MARK: f32 = 18.0;
const MODELS: f32 = 288.0;
const MODEL_ROW: f32 = 26.0;
const TALLEST: f32 = 260.0;
const LEVEL: &str = "chat-model-level";
const GAP: f32 = 4.0;

/// What the model picker shows: whether it is open, the account whose models it lists and the
/// model the keyboard stands on. Without a choice it follows the model in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picking {
    open: bool,
    browsed: Option<AccountId>,
    pointed: Option<String>,
}

impl Picking {
    #[must_use]
    pub fn new(open: bool) -> Picking {
        Picking {
            open,
            ..Picking::default()
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn browse(&mut self, account: AccountId) {
        self.browsed = Some(account);
        self.pointed = None;
    }

    pub fn point_at(&mut self, model: String) {
        self.pointed = Some(model);
    }
}

#[derive(Debug, Default)]
pub struct Models(ModelOptions);

impl Models {
    #[must_use]
    pub fn new(llm: &Llm, selection: Option<&Selection>) -> Models {
        Models(ModelOptions::new(llm, selection))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn trigger<C: Chat>(&self, picking: &Picking, width: f32) -> Element {
        let selections: Vec<Selection> = (0..self.0.options().len())
            .filter_map(|at| self.0.selection_at(at))
            .collect();
        let chose = C::chose_model();
        let mut trigger = dropdown(self.0.selected_index())
            .options(self.0.options().iter().map(named_pick))
            .placeholder(self.0.selected().map_or_else(C::pick_model, named_pick))
            .open(picking.open)
            .enabled(!self.is_empty())
            .on_toggle(C::pick_models())
            .on_select(Handler::relaying(move |reach, (at,): (usize,)| {
                chose.call(reach, (selections.get(at)?.clone(),))
            }))
            .control_size(SIZE);
        if let Some(brand) = self.0.selected_brand() {
            trigger = trigger
                .icon(brand_icon(brand))
                .icon_color(brand_color(brand));
        }
        trigger
            .width(width)
            .min_width(LEAST)
            .shrink(1.0)
            .build()
            .keyed(TRIGGER)
    }

    pub fn panel<C: Chat>(&self, picking: &Picking) -> Option<Element> {
        let groups = self.0.groups();
        if !picking.open || groups.is_empty() {
            return None;
        }
        let at = picking
            .browsed
            .and_then(|account| self.0.group_of(account))
            .or_else(|| self.0.selected_group())
            .unwrap_or_default();
        let group = &groups[at];
        let has_providers = groups.len() > 1;
        let height = groups
            .iter()
            .map(|group| MODEL_ROW * group.models().len() as f32)
            .fold(PROVIDER_ROW * groups.len() as f32, f32::max)
            .min(TALLEST);
        let width = match has_providers {
            true => PROVIDERS + MODELS,
            false => MODELS,
        };

        let columns = row! {
            if has_providers {
                self.providers::<C>(at);
                rule_upright();
            }
            page_stack(at, self.models::<C>(at, picking))
                .named(group.account())
                .grow(1.0)
                .fill_height();
        }
        .gap(Space::SNUG)
        .height(height)
        .fill_width();
        let content = column! {
            columns;
            self.levels::<C>().map(|levels| column! {
                rule();
                levels;
            }
            .gap(Space::SNUG)
            .fill_width());
        }
        .gap(Space::SNUG)
        .padding(Space::SNUG)
        .width(width);

        Some(
            popover(content)
                .flush()
                .on_dismiss(C::pick_models().map(|()| (false,)))
                .build()
                .keyed(PANEL)
                .anchored(Anchor::above(TRIGGER).offset(0.0, GAP)),
        )
    }

    fn providers<C: Chat>(&self, at: usize) -> Element {
        let groups: Rc<[ModelGroup]> = self.0.groups().into();
        let count = groups.len();
        let browsed = groups[at].account();
        let (named, chosen, moved) = (Rc::clone(&groups), Rc::clone(&groups), Rc::clone(&groups));
        let (browse, stay) = (C::browse_models(), C::browse_models());
        let moving = C::move_provider();
        let labels = groups
            .iter()
            .map(|group| group.label().to_owned())
            .collect();

        lazy_column(count, move |slot| {
            let group = &groups[slot.index];
            container(brand_mark(group.brand(), group.label(), MARK))
                .center()
                .height(PROVIDER_ROW)
                .fill_width()
                .tooltip(Tooltip::new(group.label().to_owned()).side(TooltipSide::Before))
        })
        .uniform(PROVIDER_ROW)
        .lit(true)
        .named(move |at| hash_of(named.get(at).map(ModelGroup::account)))
        .selected(at)
        .on_select(Handler::relaying(move |reach, (at,): (usize,)| {
            browse.call(reach, (chosen.get(at)?.account(),))
        }))
        .shifts_by_keys()
        .reorders(move |at| Some(Lift::new(at..at + 1, 0..=count)))
        .on_reorder(Handler::relaying(
            move |reach, (Reordered { rows, before },): (Reordered,)| {
                let before = moved.get(before).map(ModelGroup::account);
                moving.call(reach, (moved.get(rows.start)?.account(), before))?;
                stay.call(reach, (browsed,))
            },
        ))
        .typeahead(starting(labels))
        .width(PROVIDERS)
        .fill_height()
        .build()
    }

    fn models<C: Chat>(&self, at: usize, picking: &Picking) -> Element {
        let group = &self.0.groups()[at];
        let account = group.account();
        let range = group.models();
        let count = range.len();
        let in_use = self
            .0
            .selected_index()
            .filter(|at| range.contains(at))
            .map(|at| at - range.start);
        let options = &self.0.options()[range.clone()];
        let ids: Rc<[String]> = options
            .iter()
            .map(|option| option.id().to_owned())
            .collect();
        let pointed = picking
            .pointed
            .as_ref()
            .and_then(|pointed| ids.iter().position(|id| id == pointed));
        let moved = Rc::clone(&ids);
        let names = options
            .iter()
            .map(|option| option.name().to_owned())
            .collect();
        let selections: Vec<Selection> = range
            .clone()
            .filter_map(|at| self.0.selection_at(at))
            .collect();
        let neighbours = Neighbours::of(self.0.groups(), at);
        let chose = C::chose_model();
        let browse = C::browse_models();
        let point = C::point_at_model();
        let moving = C::move_model();

        list(
            options
                .iter()
                .map(|option| list_item(option.name()).keyed((account, option.id()))),
        )
        .selected(pointed.or(in_use))
        .control_size(SIZE)
        .uniform(MODEL_ROW)
        .autofocus(true)
        .on_select(Handler::relaying(move |reach, (at,): (usize,)| {
            point.call(reach, (ids.get(at)?.clone(),))
        }))
        .on_activate(Handler::relaying(move |reach, (at,): (usize,)| {
            chose.call(reach, (selections.get(at)?.clone(),))
        }))
        .activates_on_press(true)
        .on_key(Handler::relaying(
            move |reach, (key, modifiers, _): (Key, Modifiers, Option<usize>)| {
                browse.call(reach, (neighbours.toward(key, modifiers)?,))?;
                Some(true)
            },
        ))
        .shifts_by_keys()
        .reorders(move |at| Some(Lift::new(at..at + 1, 0..=count)))
        .on_reorder(Handler::relaying(
            move |reach, (Reordered { rows, before },): (Reordered,)| {
                let model = moved.get(rows.start)?.clone();
                moving.call(reach, (account, model, moved.get(before).cloned()))
            },
        ))
        .typeahead(starting(names))
        .fill()
        .build()
    }

    fn levels<C: Chat>(&self) -> Option<Element> {
        let selected = self.0.selected()?;
        let efforts = selected.efforts().to_vec();
        let nearest = selected.nearest_effort()?;
        let at = efforts.iter().position(|effort| *effort == nearest)?;
        let last = efforts.len().checked_sub(1).filter(|last| *last > 0)?;
        let widest = widest(efforts.iter().copied().map(effort_label));
        let chose = C::chose_effort();

        Some(
            row! {
                text(C::reasoning()).caption().muted().no_wrap();
                slider(at as f32)
                    .range(0.0..=last as f32)
                    .step(1.0)
                    .ticks(efforts.len())
                    .control_size(SIZE)
                    .on_change(Handler::relaying(move |reach, (at,): (f32,)| {
                        chose.call(reach, (*efforts.get(at.round() as usize)?,))
                    }))
                    .grow(1.0);
                container(motion::roll(
                    (LEVEL, at),
                    text(effort_label(nearest)).caption().medium().no_wrap(),
                ))
                .align_x(Align::End)
                .width(widest)
                .shrink(0.0);
            }
            .gap(Space::SNUG)
            .align_items(Align::Center)
            .padding(Inset::xy(Space::TIGHT, Space::NONE))
            .fill_width()
            .build(),
        )
    }
}

fn widest(labels: impl Iterator<Item = Label>) -> f32 {
    let size = theme().typography().body_size * TextRole::Caption.scale();
    labels
        .map(|label| {
            let run = TextRun::new(label, size).medium().no_wrap();
            measure_text(&run, None).width.ceil()
        })
        .fold(0.0, f32::max)
}

fn starting(names: Vec<String>) -> impl Fn(usize, &Typed<'_>) -> bool {
    move |at, typed| names.get(at).is_some_and(|name| typed.matches(name))
}

#[derive(Clone, Copy, Debug)]
struct Neighbours {
    before: Option<AccountId>,
    after: Option<AccountId>,
}

impl Neighbours {
    fn of(groups: &[ModelGroup], at: usize) -> Neighbours {
        let account = |at: usize| groups.get(at).map(ModelGroup::account);
        Neighbours {
            before: at.checked_sub(1).and_then(account),
            after: account(at + 1),
        }
    }

    fn toward(self, key: Key, modifiers: Modifiers) -> Option<AccountId> {
        match key {
            Key::ArrowLeft if modifiers == Modifiers::NONE => self.before,
            Key::ArrowRight if modifiers == Modifiers::NONE => self.after,
            _ => None,
        }
    }
}

fn named_pick(pick: &ModelOption) -> Label {
    named(pick.name(), pick.nearest_effort())
}

pub(crate) fn named(name: &str, effort: Option<Effort>) -> Label {
    match effort {
        Some(level) => Label::from(format!("{name} ({})", effort_label(level))),
        None => Label::from(name),
    }
}
