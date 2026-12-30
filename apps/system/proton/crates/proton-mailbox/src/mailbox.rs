use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rikka_proton_mail::{Event, LabelId, SystemLabel};

use crate::ask::{Ask, PAGE};
use crate::folder::{Folder, Kind};
use crate::ops::Listing;
use crate::row::{Row, RowId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Invalidation {
    pub folders: bool,
    pub listing: bool,
    pub counts: bool,
}

impl Invalidation {
    #[must_use]
    pub fn any(self) -> bool {
        self.folders || self.listing || self.counts
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Query {
    keyword: Option<String>,
    unread: bool,
}

impl Query {
    fn of(ask: &Ask) -> Query {
        Query {
            keyword: ask.keyword.clone(),
            unread: ask.unread,
        }
    }

    fn is_plain(&self) -> bool {
        self.keyword.is_none() && !self.unread
    }
}

#[derive(Debug)]
pub struct Mailbox {
    folders: Arc<Vec<Folder>>,
    shown: LabelId,
    rows: Arc<Vec<Row>>,
    query: Query,
    listed: bool,
    folder_rows: HashMap<LabelId, Arc<Vec<Row>>>,
    page: u32,
    least_next: u32,
    more: bool,
}

impl Mailbox {
    #[must_use]
    pub fn new() -> Mailbox {
        Mailbox {
            folders: Arc::new(Vec::new()),
            shown: SystemLabel::Inbox.id(),
            rows: Arc::new(Vec::new()),
            query: Query::default(),
            listed: false,
            folder_rows: HashMap::new(),
            page: 0,
            least_next: 1,
            more: false,
        }
    }

    #[must_use]
    pub fn folders(&self) -> &Arc<Vec<Folder>> {
        &self.folders
    }

    #[must_use]
    pub fn query(&self) -> &Query {
        &self.query
    }

    #[must_use]
    pub fn folder(&self, id: &LabelId) -> Option<&Folder> {
        self.folders.iter().find(|folder| &folder.id == id)
    }

    #[must_use]
    pub fn shown(&self) -> &LabelId {
        &self.shown
    }

    #[must_use]
    pub fn kind(&self) -> Kind {
        self.folder(&self.shown)
            .map_or(Kind::Inbox, |folder| folder.kind)
    }

    pub fn show(&mut self, folder: LabelId) {
        if self.shown == folder {
            return;
        }
        if self.query.is_plain() && !self.rows.is_empty() {
            self.folder_rows
                .insert(self.shown.clone(), Arc::clone(&self.rows));
        }
        self.rows = self.folder_rows.get(&folder).cloned().unwrap_or_default();
        self.shown = folder;
        self.query = Query::default();
        self.listed = false;
        self.page = 0;
        self.more = !self.rows.is_empty();
    }

    /// Has the next first page replace whatever is listed, for when rows come to mean something
    /// else.
    pub fn forget_listings(&mut self) {
        self.folder_rows.clear();
        self.listed = false;
    }

    #[must_use]
    pub fn rows(&self) -> &Arc<Vec<Row>> {
        &self.rows
    }

    #[must_use]
    pub fn row(&self, at: usize) -> Option<&Row> {
        self.rows.get(at)
    }

    #[must_use]
    pub fn place(&self, id: &RowId) -> Option<usize> {
        self.rows.iter().position(|row| &row.id == id)
    }

    /// The page to ask for next: the one after the last read, or an earlier one when rows left
    /// the list since and moved the later ones up.
    #[must_use]
    pub fn next_page(&self) -> u32 {
        let held = u32::try_from(self.rows.len()).unwrap_or(u32::MAX) / PAGE;
        held.min(self.page + 1).max(self.least_next)
    }

    #[must_use]
    pub fn has_more(&self) -> bool {
        self.more
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn set_folders(&mut self, folders: Vec<Folder>) {
        self.folders = Arc::new(folders);
        if !self.folders.iter().any(|folder| folder.id == self.shown) {
            self.shown = SystemLabel::Inbox.id();
        }
    }

    /// Takes in a page. The first page of the listing already shown renews its newest rows and
    /// leaves the older ones that were read in standing.
    pub fn apply_listing(&mut self, listing: Listing, ask: &Ask) {
        let query = Query::of(ask);
        let renews = self.listed && self.query == query && self.page > 0;
        self.query = query;
        self.listed = true;
        if !ask.is_first() {
            self.more = listing.more;
            self.page = self.page.max(ask.page);
            let rows = Arc::make_mut(&mut self.rows);
            let before = rows.len();
            let known: HashSet<RowId> = rows.iter().map(|row| row.id.clone()).collect();
            rows.extend(
                listing
                    .rows
                    .into_iter()
                    .filter(|row| !known.contains(&row.id)),
            );
            if rows.len() == before {
                self.least_next = ask.page + 1;
            }
            return;
        }
        self.least_next = 1;
        let mut rows = listing.rows;
        if renews
            && listing.more
            && let Some(oldest) = rows.last().map(|row| row.time)
        {
            let renewed: HashSet<&RowId> = rows.iter().map(|row| &row.id).collect();
            let older: Vec<Row> = self
                .rows
                .iter()
                .filter(|row| row.time <= oldest && !renewed.contains(&row.id))
                .cloned()
                .collect();
            rows.extend(older);
        } else {
            self.more = listing.more;
            self.page = 0;
        }
        self.rows = Arc::new(rows);
    }

    pub fn load_cached(&mut self, folder: &LabelId, rows: Vec<Row>) -> bool {
        if &self.shown != folder || self.listed || !self.rows.is_empty() {
            return false;
        }
        self.rows = Arc::new(rows);
        self.query = Query::default();
        self.page = 0;
        self.more = true;
        true
    }

    pub fn set_read(&mut self, ids: &[RowId], read: bool) {
        for row in self.each(ids) {
            row.unread = !read;
        }
    }

    pub fn set_starred(&mut self, ids: &[RowId], starred: bool) {
        let star = SystemLabel::Starred.id();
        for row in self.each(ids) {
            row.starred = starred;
            row.labels.retain(|label| label != &star);
            if starred {
                row.labels.push(star.clone());
            }
        }
    }

    pub fn set_label(&mut self, ids: &[RowId], label: &LabelId, on: bool) {
        for row in self.each(ids) {
            row.labels.retain(|existing| existing != label);
            if on {
                row.labels.push(label.clone());
            }
        }
    }

    fn drop_deleted(&mut self, event: &Event) {
        let messages = event
            .messages
            .iter()
            .filter(|change| change.is_deleted())
            .map(|change| RowId::Message(change.id().clone()));
        let conversations = event
            .conversations
            .iter()
            .filter(|change| change.is_deleted())
            .map(|change| RowId::Conversation(change.id().clone()));
        let deleted: Vec<RowId> = messages.chain(conversations).collect();
        if self.rows.iter().any(|row| deleted.contains(&row.id)) {
            self.remove(&deleted);
        }
    }

    pub fn remove(&mut self, ids: &[RowId]) {
        Arc::make_mut(&mut self.rows).retain(|row| !ids.contains(&row.id));
    }

    fn each<'a>(&'a mut self, ids: &'a [RowId]) -> impl Iterator<Item = &'a mut Row> {
        Arc::make_mut(&mut self.rows)
            .iter_mut()
            .filter(|row| ids.contains(&row.id))
    }

    pub fn apply_event(&mut self, event: &Event, grouped: bool) -> Invalidation {
        if event.needs_refresh() {
            return Invalidation {
                folders: true,
                listing: true,
                counts: false,
            };
        }

        self.drop_deleted(event);
        let listing = !event.messages.is_empty() || !event.conversations.is_empty();
        let counts = match grouped {
            true => event.conversation_counts.as_deref(),
            false => event.message_counts.as_deref(),
        };
        let counted = counts.is_some();
        for count in counts.unwrap_or_default() {
            if let Some(folder) = Arc::make_mut(&mut self.folders)
                .iter_mut()
                .find(|folder| folder.id == count.label_id)
            {
                folder.unread = count.unread;
                folder.total = count.total;
            }
        }
        Invalidation {
            folders: !event.labels.is_empty() || (listing && !counted),
            listing,
            counts: counted,
        }
    }
}

impl Default for Mailbox {
    fn default() -> Mailbox {
        Mailbox::new()
    }
}
