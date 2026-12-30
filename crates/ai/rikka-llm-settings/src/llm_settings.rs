use rikka_llm_accounts::{Account, AccountId, AccountsChanged, Llm};
use rikka_widgets::column;

use crate::account_page;
use crate::accounts::Accounts;
use crate::add;
use crate::language::Language;
use crate::leaving;
use crate::notice::notice;
use crate::overview;
use crate::prelude::*;
use crate::screen::{Choice, Screen};
use crate::usage::Usage;

const FOLLOW: &str = "llm-settings.follow";
const UNAVAILABLE: &str = "llm-settings.notice.unavailable";
const ACCOUNTS_ERROR: &str = "llm-settings.notice.accounts";

/// The AI settings: a list of accounts, and a page for each account and for adding one.
///
/// The host draws the way back: [`trail`](LlmSettings::trail) names the pages below the list,
/// [`climb`](LlmSettings::climb) returns to one, and [`turn`](LlmSettings::turn) tells pages apart.
/// It also lays [`prompt`](LlmSettings::prompt) over the whole window it shows the settings in.
#[derive(Debug, State)]
pub struct LlmSettings {
    pub(crate) llm: Llm,
    pub(crate) accounts: Accounts,
    pub(crate) usage: Usage,
    pub(crate) language: Language,
    screen: Screen,
    pointed: Option<Choice>,
    leaving: Option<AccountId>,
}

impl LlmSettings {
    #[must_use]
    pub fn load() -> LlmSettings {
        let llm = Llm::load();
        LlmSettings {
            accounts: Accounts::new(&llm),
            language: Language::new(&llm),
            usage: Usage::default(),
            llm,
            screen: Screen::default(),
            pointed: None,
            leaving: None,
        }
    }

    pub fn open(&mut self) {
        self.llm.reload();
        self.accounts.reread(&self.llm);
        self.language.reread(&self.llm);
        self.usage.reread(&self.llm);
        if let Some(changes) = self.llm.changes() {
            stream_keyed(
                FOLLOW,
                changes,
                |settings: &mut LlmSettings, announced: AccountsChanged| {
                    motion::reshape();
                    settings.llm.apply_change(announced);
                    settings.accounts.follow(&settings.llm);
                    settings.settle();
                },
            );
        }
    }

    pub fn close(&mut self) {
        cancel(FOLLOW);
        self.go(Screen::Overview);
        self.language.commit(&mut self.llm);
    }

    /// The names of the pages from below the account list down to the one shown.
    #[must_use]
    pub fn trail(&self) -> Vec<Label> {
        self.screen.trail(&self.llm)
    }

    /// Returns to the page `depth` steps down the trail, `0` being the account list.
    pub fn climb(&mut self, depth: usize) {
        self.go(self.screen.above(depth));
    }

    /// Where the page shown stands among the others, larger the deeper it is.
    #[must_use]
    pub fn turn(&self) -> usize {
        self.screen.turn()
    }

    /// The question waiting for an answer, as layers centred on the element keyed `stage`.
    #[must_use]
    pub fn prompt(&self, stage: &'static str) -> Vec<Element> {
        self.leaving
            .and_then(|id| self.llm.account(id))
            .map(|account| leaving::prompt(account).centered_on(stage).with_scrim())
            .unwrap_or_default()
    }

    pub(crate) fn is_default(&self, account: AccountId) -> bool {
        self.llm.selected_account().map(Account::id) == Some(account)
    }

    pub(crate) fn go(&mut self, screen: Screen) {
        self.accounts.put_away(&mut self.llm);
        if screen == Screen::NewEndpoint {
            self.accounts.write_endpoint();
        }
        self.leaving = None;
        self.pointed = None;
        self.screen = screen;
    }

    pub(crate) fn point(&mut self, choice: Choice) {
        self.pointed = Some(choice);
    }

    pub(crate) fn pointed(&self, choices: &[Choice]) -> Option<usize> {
        let pointed = self.pointed?;
        choices.iter().position(|choice| *choice == pointed)
    }

    pub(crate) fn ask_to_leave(&mut self, account: AccountId) {
        self.leaving = Some(account);
    }

    pub(crate) fn answer_leaving(&mut self, accepted: bool) {
        let Some(account) = self.leaving.take().filter(|_| accepted) else {
            return;
        };
        self.accounts.leave(account, &mut self.llm);
        self.go(Screen::Overview);
    }

    fn settle(&mut self) {
        if let Screen::Account(id) = self.screen
            && self.llm.account(id).is_none()
        {
            self.go(Screen::Overview);
        }
    }
}

pub fn llm_settings(settings: &LlmSettings) -> impl View {
    let page = match settings.screen {
        Screen::Overview => overview::view(settings).any(),
        Screen::Add => add::view(settings).any(),
        Screen::NewEndpoint => add::endpoint(settings).any(),
        Screen::Account(id) => match settings.llm.account(id) {
            Some(account) => account_page::view(settings, account).any(),
            None => Element::empty(),
        },
    };

    column! {
            settings.llm.unavailable().map(|reason| {
                notice(
                    UNAVAILABLE,
                    banner(tr!("llm-settings.unavailable", reason = reason))
                        .symbol(MaterialSymbol::CLOUD_OFF)
                        .tint(palette().warning),
                )
            });
            settings.accounts
                .error()
                .map(|message| notice(ACCOUNTS_ERROR, banner(message).tint(palette().warning)));
            page;
    }
    .gap(Space::ROOMY)
    .fill_width()
}
