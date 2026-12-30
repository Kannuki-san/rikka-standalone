use std::io;
use std::sync::Arc;

use rikka_app::prelude::*;
use rikka_file_admin::Admin;
use rikka_file_view::unreadable;

use crate::viewer::Viewer;

#[derive(Debug)]
pub(crate) enum StatusView {
    Empty,
    Unsupported,
    TextOnly,
    Denied,
    Unreadable(Arc<io::Error>),
}

impl StatusView {
    pub(crate) fn cannot_read(error: &Arc<io::Error>) -> Self {
        match Admin::can_lift(error) {
            true => Self::Denied,
            false => Self::Unreadable(Arc::clone(error)),
        }
    }

    pub(crate) fn stage(&self) -> Element {
        let message = self.message();
        let name = message.to_string();
        let page = status_page(self.symbol(), message);
        let page = match self.remedy() {
            Some(remedy) => page.action(remedy.primary()),
            None => page,
        };
        motion::swap(name, page.grow(1.0))
    }

    fn symbol(&self) -> MaterialSymbol {
        match self {
            Self::Empty => MaterialSymbol::VISIBILITY,
            Self::Unsupported => MaterialSymbol::BROKEN_IMAGE,
            Self::TextOnly => MaterialSymbol::SHIELD_PERSON,
            Self::Denied => MaterialSymbol::LOCK,
            Self::Unreadable(_) => MaterialSymbol::ERROR,
        }
    }

    fn message(&self) -> Label {
        match self {
            Self::Empty => tr!("viewer.status.empty"),
            Self::Unsupported => tr!("viewer.status.unsupported"),
            Self::TextOnly => tr!("viewer.status.admin-text-only"),
            Self::Denied => tr!("viewer.status.denied"),
            Self::Unreadable(error) => unreadable(error.as_ref()),
        }
    }

    fn remedy(&self) -> Option<Button> {
        match self {
            Self::Empty => Some(button(text(tr!("viewer.open.action"))).on_press(Viewer::choose)),
            Self::Denied => Some(
                button(text(tr!("viewer.status.open-as-admin"))).on_press(Viewer::open_as_admin),
            ),
            Self::Unsupported | Self::TextOnly | Self::Unreadable(_) => None,
        }
    }
}
