use files_core::Location;
use files_find::{Batch, Finder, Options, Query, Report, Round};
use rikka_ui::TextDocument;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Scope {
    pub(crate) hidden: bool,
    pub(crate) contents: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Finding {
    text: TextDocument,
    searched: u64,
    finder: Finder,
}

impl Finding {
    pub(crate) fn text(&self) -> &TextDocument {
        &self.text
    }

    pub(crate) fn has_query(&self) -> bool {
        !self.text.text().trim().is_empty()
    }

    pub(crate) fn query_revision(&self) -> u64 {
        self.searched
    }

    pub(crate) fn query_changed(&mut self) -> bool {
        let written = self.text.revision();
        let changed = self.searched != written;
        self.searched = written;
        changed
    }

    pub(crate) fn start(
        &mut self,
        at: &Location,
        scope: Scope,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> bool {
        let typed = self.text.text();
        let query = Query {
            name: typed.clone(),
            contents: match scope.contents {
                true => typed,
                false => String::new(),
            },
            options: Options {
                hidden: scope.hidden,
                ..Options::default()
            },
        };
        self.finder.start(at, &query, report)
    }

    pub(crate) fn hear(&mut self, report: Report) -> Option<Batch> {
        self.finder.hear(report)
    }

    pub(crate) fn clear(&mut self) {
        self.finder.stop();
        self.text.set_text("");
    }

    pub(crate) fn round(&self) -> Round {
        self.finder.round()
    }

    pub(crate) fn is_current(&self, round: Round) -> bool {
        self.finder.is_current(round)
    }

    pub(crate) fn is_active(&self) -> bool {
        self.finder.is_active()
    }

    pub(crate) fn is_running(&self) -> bool {
        self.finder.is_running()
    }

    pub(crate) fn count(&self) -> usize {
        self.finder.count()
    }
}
