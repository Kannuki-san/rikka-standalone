use crate::prelude::*;
use rikka_llm::{Trouble, Window};
use rikka_llm_accounts::{Account, AccountId, Reading, Readings, UsageQuery, UsageReport};
use rikka_usage_bar::usage_bar;
use rikka_widgets::{column, row};

use crate::llm_settings::LlmSettings;
use crate::notice::notice;
use crate::rows::{asking, muted};

const TROUBLE: &str = "llm-settings.usage.trouble";
const BAR: &str = "llm-settings.usage.bar";
const ASKING: &str = "llm-settings.usage.asking";
const UNMETERED: &str = "llm-settings.usage.unmetered";

#[derive(Debug, Default)]
pub(crate) struct Usage {
    readings: Readings,
}

impl Usage {
    pub(crate) fn reading(&self, account: AccountId) -> Option<&Reading> {
        self.readings.get(account)
    }

    pub(crate) fn reread(&mut self, llm: &rikka_llm_accounts::Llm) {
        self.readings.request(llm).into_iter().for_each(gauge);
    }

    pub(crate) fn reread_account(&mut self, llm: &rikka_llm_accounts::Llm, account: AccountId) {
        self.readings
            .request_for(llm, account)
            .into_iter()
            .for_each(gauge);
    }
}

fn gauge(query: UsageQuery) {
    spawn(
        query.run(),
        |settings: &mut LlmSettings, gauged: UsageReport| {
            motion::reshape();
            settings.usage.readings.record(gauged);
        },
    );
}

pub(crate) fn view(usage: &Usage, account: &Account) -> Option<Element> {
    if !account.is_metered() {
        return None;
    }

    let reading = usage.reading(account.id());
    let windows = reading.map_or(&[] as &[Window], Reading::windows);

    Some(
        column! {
            heading();
            reading.and_then(Reading::error).map(trouble);
            for (at, window) in windows.iter().enumerate() {
                motion::unfold((BAR, at), usage_bar(window));
            }
            if windows.is_empty() {
                if reading.is_some_and(Reading::is_pending) {
                    motion::swap(ASKING, asking(tr!("llm-settings.asking")));
                } else {
                    motion::swap(UNMETERED, muted(tr!("llm-settings.unmetered")));
                }
            }
        }
        .gap(Space::NORMAL)
        .fill_width()
        .build(),
    )
}

fn trouble(trouble: &Trouble) -> Element {
    notice(
        TROUBLE,
        banner(trouble.reason().to_owned()).tint(palette().warning),
    )
}

fn heading() -> impl View {
    row! {
        text(tr!("llm-settings.usage")).label().medium().grow(1.0);
        button(
            row! {
                icon(MaterialSymbol::REFRESH).extent(Length::px(14.0));
                text(tr!("llm-settings.refresh")).caption();
            }
            .gap(Space::TIGHT)
            .align_items(Align::Center),
        )
        .ghost()
        .small()
        .on_press(|settings: &mut LlmSettings| settings.usage.reread(&settings.llm));
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
}
