use ade_thread::{Opening, Thread};
use rikka_app::prelude::*;

use crate::project::act::given;
use crate::project::realm::Lifetime;

use super::{Project, read_thread};

impl Project {
    pub(super) fn request_title(&self, thread: &str) {
        if self.lifetime_of(thread) == Lifetime::Temporary {
            return;
        }
        let Some(runner) = self.runners.get(thread) else {
            return;
        };
        let (Some(hired), Some(opening)) = (runner.hired().cloned(), Opening::of(runner.thread()))
        else {
            return;
        };
        let thread = thread.to_owned();
        spawn(
            async move { opening.title(&hired).await },
            given(
                move |project, titled: rikka_llm::Result<Option<String>>| match titled {
                    Ok(Some(title)) => {
                        project.retitle(&thread, move |held| held.accept_title(&title));
                    }
                    Ok(None) => skip_view(),
                    Err(error) => {
                        tracing::info!(%error, "a thread keeps its first words as title");
                        skip_view();
                    }
                },
            ),
        );
    }

    pub(crate) fn rename(&mut self, thread: &str, title: String) {
        self.retitle(thread, move |held| held.rename(&title));
    }

    fn retitle(&mut self, id: &str, change: impl Fn(&mut Thread) + 'static) {
        if let Some(held) = self.thread_mut_of(id) {
            change(held);
            self.keep(id);
            return;
        }
        let Some(store) = self.store.clone().filter(|_| self.threads.is_listed(id)) else {
            skip_view();
            return;
        };
        let reading = store.clone();
        let requested = id.to_owned();
        let id = requested.clone();
        spawn_blocking(
            move || read_thread(&reading, &requested),
            given(move |project, read: Result<Box<Thread>, String>| {
                if let Some(held) = project.thread_mut_of(&id) {
                    change(held);
                    project.keep(&id);
                    return;
                }
                match read {
                    Ok(mut thread) if project.threads.is_listed(&id) => {
                        change(&mut thread);
                        store.keep(&thread);
                        project.threads.list(thread.summary());
                    }
                    Ok(_) => skip_view(),
                    Err(reason) => {
                        let message = tr!("ade.chat.unreadable", reason = &reason).into();
                        project.report_error(message, None);
                    }
                }
            }),
        );
    }
}
