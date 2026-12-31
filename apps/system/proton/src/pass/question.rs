use proton_vaults::{ItemScope, ItemType, Location};
use rikka_app::prelude::*;
use rikka_proton_pass::{ItemId, ShareId};

use crate::pass::Pass;
use crate::pass::editor::Editor;
use crate::pass::sheet::STAGE;

#[derive(Clone, Debug)]
pub(crate) enum Question {
    DropVault { share: ShareId, name: String },
    Erase { title: String },
    Discard(Next),
}

#[derive(Clone, Debug)]
pub(crate) enum Next {
    Choose(Option<Location>),
    Show(ItemScope),
    Select(ShareId, ItemId),
    Write(ItemType),
    WriteVault,
    EditVault(ShareId),
    Close,
}

impl Pass {
    pub(crate) fn is_unsaved(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::is_changed)
    }

    pub(super) fn asks_before(&mut self, next: Next) -> bool {
        let unsaved = self.is_unsaved();
        if unsaved {
            self.question = Some(Question::Discard(next));
        }
        unsaved
    }

    pub(super) fn ask_drop_vault(&mut self) {
        let Some(vault) = self
            .form
            .as_ref()
            .and_then(|form| form.share())
            .and_then(|share| self.vaults.vault(share))
        else {
            return;
        };
        self.question = Some(Question::DropVault {
            share: vault.share.clone(),
            name: vault.name.clone(),
        });
    }

    pub(super) fn ask_erase(&mut self) {
        let Some(opened) = self.opened.as_ref() else {
            return;
        };
        self.question = Some(Question::Erase {
            title: opened.title.clone(),
        });
    }

    fn answer(&mut self, accepted: bool) {
        let Some(question) = self.question.take().filter(|_| accepted) else {
            return;
        };
        match question {
            Question::DropVault { share, .. } => self.drop_vault(share),
            Question::Erase { .. } => self.erase(),
            Question::Discard(next) => {
                self.editor = None;
                self.go_on(next);
            }
        }
    }

    fn go_on(&mut self, next: Next) {
        match next {
            Next::Choose(at) => self.choose(at),
            Next::Show(scope) => self.show(scope),
            Next::Select(share, id) => self.select_item(share, id),
            Next::Write(item_type) => self.write(item_type),
            Next::WriteVault => self.write_vault(),
            Next::EditVault(share) => self.edit_vault(&share),
            Next::Close => {}
        }
    }
}

pub(super) fn view(question: &Question) -> Element {
    let (key, title, body, accept) = match question {
        Question::DropVault { name, .. } => (
            "proton-pass-vault-drop",
            tr!("proton.pass.delete-title", name = name.as_str()),
            tr!("proton.pass.vault-drop-body"),
            tr!("proton.pass.delete"),
        ),
        Question::Erase { title } => (
            "proton-pass-erase",
            tr!("proton.pass.delete-title", name = title.as_str()),
            tr!("proton.pass.erase-body"),
            tr!("proton.pass.delete"),
        ),
        Question::Discard(_) => (
            "proton-pass-discard",
            tr!("proton.pass.discard-title"),
            tr!("proton.pass.discard-body"),
            tr!("proton.pass.discard"),
        ),
    };
    confirm_prompt(title, body, accept, Pass::answer)
        .keyed(key)
        .centered_on(STAGE)
        .build()
}
