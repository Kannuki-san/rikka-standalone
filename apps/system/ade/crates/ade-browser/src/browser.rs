use std::sync::{Arc, Weak};
use std::time::Duration;

use ade_turns::{Touch, Turns};
use rikka_omnibox::{Intent, SearchEngines, classify};
use rikka_sync::Mutex;
use rikka_tool::{Reply, ToolKitSet};
use rikka_web::{Dialog, NewSessionRequest, Session, SessionSettings};

use crate::engine::Engine;
use crate::kit;
use crate::order::Order;
use crate::script::Control;
use crate::tab::Tab;
use crate::{Told, act, look};

const MOST_NOTES: usize = 20;

type Watcher = Arc<dyn Fn() + Send + Sync>;

/// One conversation's tabs in the agents' browser, with the tools that work them.
#[derive(Clone)]
pub struct Browser(Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) engine: Engine,
    patience: Duration,
    shelf: ToolKitSet,
    tabs: Mutex<Tabs>,
    notes: Mutex<Notes>,
    turn: tokio::sync::Mutex<()>,
    pub(crate) turns: Turns,
    pub(crate) control: tokio::sync::Mutex<Option<Arc<Control>>>,
    watcher: Mutex<Option<Watcher>>,
}

#[derive(Default)]
struct Tabs {
    last: u64,
    open: Vec<Arc<Tab>>,
    active: Option<u64>,
    resting: bool,
}

#[derive(Default)]
struct Notes {
    switched: Option<u64>,
    said: Vec<String>,
    unsaid: usize,
}

impl Notes {
    fn say(&mut self, note: String) {
        match self.said.len() < MOST_NOTES {
            true => self.said.push(note),
            false => self.unsaid += 1,
        }
    }

    fn take(&mut self) -> Option<String> {
        let Notes {
            switched,
            mut said,
            unsaid,
        } = std::mem::take(self);
        said.extend(switched.map(|tab| format!("the person switched to tab {tab}")));
        if unsaid > 0 {
            said.push(format!("and {unsaid} more"));
        }
        (!said.is_empty()).then(|| said.join("; "))
    }
}

/// Where a tab's own buttons take it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Steering {
    Back,
    Forward,
    Reload,
    Stop,
}

/// A tab as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownTab {
    pub id: u64,
    pub active: bool,
    pub title: String,
    pub uri: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub session: Session,
    pub dialog: Option<ShownDialog>,
}

/// A page's question that waits for the agent or the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownDialog {
    pub message: String,
    pub asks: bool,
}

impl ShownDialog {
    fn new(dialog: &Dialog) -> ShownDialog {
        ShownDialog {
            message: dialog.message.clone(),
            asks: dialog.kind != rikka_web::DialogKind::Alert,
        }
    }
}

impl Browser {
    /// A browser whose tabs close once neither the agent nor the person used them for `patience`.
    #[must_use]
    pub fn new(engine: Engine, patience: Duration) -> Browser {
        let inner = Arc::new(Inner {
            engine: engine.clone(),
            patience,
            shelf: ToolKitSet::new(),
            tabs: Mutex::default(),
            notes: Mutex::default(),
            turn: tokio::sync::Mutex::default(),
            turns: Turns::default(),
            control: tokio::sync::Mutex::default(),
            watcher: Mutex::default(),
        });
        engine.serves(&inner);
        match kit::toolkit(&inner) {
            Ok(kit) => inner.shelf.replace([kit]),
            Err(error) => tracing::error!(%error, "the browser has no tools"),
        }
        Browser(inner)
    }

    #[must_use]
    pub fn isolated(&self) -> Browser {
        Browser::new(self.0.engine.clone(), self.0.patience)
    }

    #[must_use]
    pub fn shelf(&self) -> &ToolKitSet {
        &self.0.shelf
    }

    #[must_use]
    pub fn tabs(&self) -> Vec<ShownTab> {
        let tabs = self.0.tabs.lock();
        tabs.open
            .iter()
            .map(|tab| {
                let page = tab.page();
                ShownTab {
                    id: tab.id,
                    active: tabs.active == Some(tab.id),
                    title: page.title,
                    uri: page.uri,
                    loading: page.loading,
                    can_go_back: page.can_go_back,
                    can_go_forward: page.can_go_forward,
                    session: tab.session.clone(),
                    dialog: tab.dialog(ShownDialog::new),
                }
            })
            .collect()
    }

    /// Calls `watcher`, from any thread, whenever [`Browser::tabs`] may have changed.
    pub fn watch(&self, watcher: impl Fn() + Send + Sync + 'static) {
        *self.0.watcher.lock() = Some(Arc::new(watcher));
    }

    /// Who is using the pages; the agent waits while the person does.
    #[must_use]
    pub fn turns(&self) -> &Turns {
        &self.0.turns
    }

    pub fn select(&self, id: u64) {
        self.0.turns.mark_used();
        self.0.activate(id);
        self.0.notes.lock().switched = Some(id);
    }

    pub fn close(&self, id: u64) {
        if let Some(tab) = self.0.tab(Some(id)) {
            self.0.turns.mark_used();
            tab.session.close();
            self.0.gone(id);
            self.0.note(format!("the person closed tab {id}"));
        }
    }

    /// Closes every tab as the person does, which the agent hears of.
    pub fn close_all(&self) {
        for tab in self.tabs() {
            self.close(tab.id);
        }
    }

    /// Closes every tab for the agent, and tells whether any was open.
    pub fn put_away(&self) -> bool {
        let tabs = self.0.tabs.lock().take();
        self.0.close(&tabs);
        !tabs.is_empty()
    }

    /// Works a tab as the person does with its buttons.
    pub fn steer(&self, id: u64, steering: Steering) {
        let Some(tab) = self.0.tab(Some(id)) else {
            return;
        };
        self.0.turns.person(Touch::Used);
        match steering {
            Steering::Back => tab.session.go_back(),
            Steering::Forward => tab.session.go_forward(),
            Steering::Reload => tab.session.reload(),
            Steering::Stop => tab.session.stop(),
        }
    }

    /// Opens what the person typed into the address field: an address or words to search for.
    pub fn visit(&self, id: u64, typed: &str) {
        let Some(tab) = self.0.tab(Some(id)) else {
            return;
        };
        self.0.turns.person(Touch::Used);
        let engines = SearchEngines::builtin();
        match classify(typed, &engines).intent() {
            Intent::Empty => {}
            Intent::Navigate(destination) => tab.session.load(destination.url().as_str()),
            Intent::Search(search) => tab.session.load(search.url().as_str()),
        }
    }

    pub fn answer_dialog(&self, id: u64, accept: bool) {
        self.0.turns.person(Touch::Used);
        if let Some(tab) = self.0.tab(Some(id))
            && let Err(error) = tab.answer_dialog(accept, None, &self.0)
        {
            tracing::debug!(error, "the dialog was answered already");
        }
    }
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Browser")
            .field("tabs", &self.0.tabs.lock().open.len())
            .finish_non_exhaustive()
    }
}

impl Tabs {
    fn take(&mut self) -> Vec<Arc<Tab>> {
        self.active = None;
        std::mem::take(&mut self.open)
    }
}

impl Inner {
    pub(crate) async fn serve(self: Arc<Inner>, order: Order) -> Told<Reply> {
        let _lease = self.engine.lease();
        let _at_work = self.turns.at_work();
        let _turn = self.turn.lock().await;
        self.turns.rested().await;
        let answer = self.work(order).await;
        if self.turns.take_untold() {
            self.note("the person used the browser".to_owned());
        }
        let Some(notes) = self.notes.lock().take() else {
            return answer;
        };
        Reply::append_to(answer, &format!("\n\nMeanwhile: {notes}"))
    }

    async fn work(self: &Arc<Inner>, order: Order) -> Told<Reply> {
        Ok(match order {
            Order::Open { url, new_tab } => look::open(self, &url, new_tab).await?,
            Order::Look { tab, look } => look::look(&self.needed(tab)?, &look).await?,
            Order::Act { tab, steps, after } => {
                act::act(self, &self.needed(tab)?, steps, after).await?
            }
            Order::Run {
                tab,
                script,
                patience,
            } => {
                if let Some(tab) = tab {
                    self.needed(Some(tab))?;
                    self.activate(tab);
                }
                Control::run(self, &script, patience).await?
            }
            Order::Tabs => Reply::new(self.listing()),
            Order::Select(tab) => {
                self.needed(Some(tab))?;
                self.activate(tab);
                Reply::new(self.listing())
            }
            Order::Close(tab) => {
                self.needed(Some(tab))?.session.close();
                self.gone(tab);
                Reply::new(self.listing())
            }
        })
    }

    fn close(&self, tabs: &[Arc<Tab>]) {
        for tab in tabs {
            tab.session.close();
        }
        if !tabs.is_empty() {
            self.changed();
        }
    }

    fn rest(&self) -> bool {
        let tabs = {
            let mut tabs = self.tabs.lock();
            if !tabs.open.is_empty() && !self.turns.unused_in(self.patience).is_zero() {
                return false;
            }
            tabs.resting = false;
            if !tabs.open.is_empty() {
                let pages: Vec<String> = tabs.open.iter().map(|tab| tab.page().uri).collect();
                self.note(format!(
                    "the browser had closed, since nobody used it for a while; open were {}",
                    pages.join(", ")
                ));
            }
            tabs.take()
        };
        self.close(&tabs);
        true
    }

    pub(crate) async fn forget_scripts(&self) {
        self.control.lock().await.take();
    }

    pub(crate) fn note(&self, note: String) {
        self.notes.lock().say(note);
    }

    pub(crate) fn holds(&self, session: &Session) -> bool {
        let tabs = self.tabs.lock();
        tabs.open.iter().any(|tab| tab.session == *session)
    }

    pub(crate) fn tab(&self, id: Option<u64>) -> Option<Arc<Tab>> {
        let tabs = self.tabs.lock();
        let id = id.or(tabs.active)?;
        tabs.open.iter().find(|tab| tab.id == id).cloned()
    }

    pub(crate) fn needed(&self, id: Option<u64>) -> Told<Arc<Tab>> {
        self.tab(id).ok_or_else(|| match id {
            Some(id) => format!("there is no tab {id}\n{}", self.listing()),
            None => "no page is open; open one first".to_owned(),
        })
    }

    pub(crate) fn new_tab(self: &Arc<Inner>) -> Told<Arc<Tab>> {
        let session = self.engine.session(SessionSettings::new())?;
        Ok(self.keep(session, true))
    }

    pub(crate) fn adopt(self: &Arc<Inner>, request: NewSessionRequest) {
        let uri = request.uri.clone();
        let tab = self.keep(request.open(), true);
        self.note(format!("the page opened tab {} at {uri}", tab.id));
    }

    fn keep(self: &Arc<Inner>, session: Session, active: bool) -> Arc<Tab> {
        let (tab, resting) = {
            let mut tabs = self.tabs.lock();
            tabs.last += 1;
            let tab = Arc::new(Tab::new(tabs.last, session, self.engine.lease()));
            tabs.open.push(Arc::clone(&tab));
            if active {
                tabs.active = Some(tab.id);
            }
            (tab, std::mem::replace(&mut tabs.resting, true))
        };
        if !resting {
            self.engine.spawn(rest_unused(
                Arc::downgrade(self),
                self.turns.clone(),
                self.patience,
            ));
        }
        self.engine
            .spawn(Arc::clone(&tab).follow(Arc::downgrade(self)));
        self.changed();
        tab
    }

    pub(crate) fn activate(&self, id: u64) {
        self.tabs.lock().active = Some(id);
        self.changed();
    }

    pub(crate) fn gone(&self, id: u64) {
        {
            let mut tabs = self.tabs.lock();
            let Some(at) = tabs.open.iter().position(|tab| tab.id == id) else {
                return;
            };
            tabs.open.remove(at);
            if tabs.active == Some(id) {
                let next = at.min(tabs.open.len().saturating_sub(1));
                tabs.active = tabs.open.get(next).map(|tab| tab.id);
            }
        }
        self.changed();
    }

    pub(crate) fn changed(&self) {
        let watcher = self.watcher.lock().clone();
        if let Some(watcher) = watcher {
            watcher();
        }
    }

    pub(crate) fn listing(&self) -> String {
        let tabs = self.tabs.lock();
        if tabs.open.is_empty() {
            return "No tab is open.".to_owned();
        }
        tabs.open
            .iter()
            .map(|tab| {
                let page = tab.page();
                let mark = match tabs.active == Some(tab.id) {
                    true => " (active)",
                    false => "",
                };
                format!("- tab {}{mark}: {} — {}", tab.id, page.title, page.uri)
            })
            .collect::<Vec<String>>()
            .join("\n")
    }
}

async fn rest_unused(browser: Weak<Inner>, turns: Turns, patience: Duration) {
    loop {
        turns.unused_for(patience).await;
        if browser.upgrade().is_none_or(|browser| browser.rest()) {
            return;
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for tab in self.tabs.lock().open.drain(..) {
            tab.session.close();
        }
    }
}
