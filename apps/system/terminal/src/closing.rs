use rikka_app::prelude::*;

use crate::terminal::Terminal;

const PROMPT: &str = "rikka.terminal.closing";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Tab(u64),
    Window,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Closing {
    target: Target,
    running: Vec<String>,
}

impl Closing {
    pub(crate) fn tab(tab: u64, running: String) -> Closing {
        Closing {
            target: Target::Tab(tab),
            running: vec![running],
        }
    }

    pub(crate) fn window(running: Vec<String>) -> Closing {
        Closing {
            target: Target::Window,
            running,
        }
    }

    pub(crate) fn is_of(&self, tab: u64) -> bool {
        self.target == Target::Tab(tab)
    }

    pub(crate) fn prompt(&self, stage: &'static str) -> Vec<Element> {
        confirm_prompt(
            match self.target {
                Target::Tab(_) => tr!("terminal.closing.tab"),
                Target::Window => tr!("terminal.closing.window"),
            },
            tr!(
                "terminal.closing.running",
                commands = self.running.join(", ").as_str()
            ),
            tr!("terminal.closing.close"),
            Terminal::answer_closing,
        )
        .keyed(PROMPT)
        .centered_on(stage)
        .with_scrim()
    }

    pub(crate) fn close(self, terminal: &mut Terminal) {
        match self.target {
            Target::Tab(tab) => terminal.close_tab_of(tab),
            Target::Window => request_window(WindowRequest::Close),
        }
    }
}
