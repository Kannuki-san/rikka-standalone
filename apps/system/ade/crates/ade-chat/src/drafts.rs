use std::collections::HashMap;

use ade_thread::Attachment;
use rikka_ui::TextDocument;

#[derive(Debug, Default)]
pub struct Draft {
    pub text: TextDocument,
    pub attached: Vec<Attachment>,
}

impl Draft {
    #[must_use]
    pub fn new(text: TextDocument, attached: Vec<Attachment>) -> Self {
        Self { text, attached }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.attached.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct Drafts {
    drafts: HashMap<String, Draft>,
}

impl Drafts {
    pub fn stash(&mut self, id: &str, draft: Draft) {
        if !draft.is_empty() {
            self.drafts.insert(id.to_owned(), draft);
        } else {
            self.drafts.remove(id);
        }
    }

    pub fn add(&mut self, id: &str, attachments: Vec<Attachment>, typed: Option<&str>) {
        let mut draft = self.restore(id).unwrap_or_default();
        draft.attached.extend(attachments);
        if let Some(typed) = typed {
            draft.text.insert(typed);
        }
        self.stash(id, draft);
    }

    pub fn restore(&mut self, id: &str) -> Option<Draft> {
        self.drafts.remove(id)
    }

    pub fn forget(&mut self, id: &str) {
        self.drafts.remove(id);
    }
}
