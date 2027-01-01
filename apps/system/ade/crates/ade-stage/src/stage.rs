use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ade_browser::{Browser, Engine};
use ade_computer::Computer;
use ade_tools::{Entry, Machine};
use ade_turns::Kept;
use rikka_embed::{Embed, EmbedBuilder};
use rikka_file_edit::History;
use rikka_prompt::{Facts, Prompt};
use rikka_tool::{Function, ToolKitSet};

use crate::closing;
use crate::hosted::{HostedApps, Hosting};
use crate::installed::Installed;

/// Makes the screens the agent's apps open on.
#[derive(Clone)]
pub struct Embedding(Arc<dyn Fn() -> EmbedBuilder + Send + Sync>);

impl Embedding {
    pub fn new(describe: impl Fn() -> EmbedBuilder + Send + Sync + 'static) -> Embedding {
        Embedding(Arc::new(describe))
    }

    pub(crate) fn start(&self) -> rikka_embed::Result<Embed> {
        (self.0)().start()
    }
}

impl std::fmt::Debug for Embedding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Embedding").finish_non_exhaustive()
    }
}

/// Everything one agent works on by itself: its computer, browser and apps. Each closes once
/// neither the agent nor the person used it for a while, and all of them with the last clone.
#[derive(Clone, Debug)]
pub struct Stage {
    screens: Option<Screens>,
    apps: HostedApps,
}

/// What reaches beyond the folder a conversation works in.
#[derive(Clone, Debug)]
struct Screens {
    computer: Computer,
    browser: Browser,
}

impl Screens {
    fn isolated(&self) -> Screens {
        Screens {
            computer: self.computer.isolated(),
            browser: self.browser.isolated(),
        }
    }
}

impl Stage {
    /// A stage whose apps run in `root`, the folder the conversation works in. What goes unused for
    /// `patience` closes.
    #[must_use]
    pub fn new(
        engine: Engine,
        installed: Installed,
        embedding: Embedding,
        patience: Duration,
        root: impl Into<PathBuf>,
    ) -> Stage {
        Stage {
            screens: Some(Screens {
                computer: Computer::new(patience),
                browser: Browser::new(engine, patience),
            }),
            apps: HostedApps::new(Hosting {
                installed,
                embedding,
                patience,
                root: root.into(),
                is_confined: false,
            }),
        }
    }

    /// A stage for a conversation that may touch nothing but `root`: no computer or browser, and
    /// only the apps that keep to a folder.
    #[must_use]
    pub fn confined(
        installed: Installed,
        embedding: Embedding,
        patience: Duration,
        root: impl Into<PathBuf>,
    ) -> Stage {
        Stage {
            screens: None,
            apps: HostedApps::new(Hosting {
                installed,
                embedding,
                patience,
                root: root.into(),
                is_confined: true,
            }),
        }
    }

    fn beside(&self, apps: HostedApps) -> Arc<dyn Machine> {
        Arc::new(Stage {
            screens: self.screens.as_ref().map(Screens::isolated),
            apps,
        })
    }

    #[must_use]
    pub fn of(machine: &dyn Machine) -> Option<&Stage> {
        let machine: &dyn Any = machine;
        machine.downcast_ref::<Stage>()
    }

    #[must_use]
    pub fn computer(&self) -> Option<&Computer> {
        self.screens.as_ref().map(|screens| &screens.computer)
    }

    #[must_use]
    pub fn browser(&self) -> Option<&Browser> {
        self.screens.as_ref().map(|screens| &screens.browser)
    }

    #[must_use]
    pub fn apps(&self) -> &HostedApps {
        &self.apps
    }

    /// Counts everything as used until what this returns is dropped.
    #[must_use]
    pub fn keep_open(&self) -> Vec<Kept> {
        let screens = self
            .screens
            .iter()
            .flat_map(|screens| [screens.computer.turns(), screens.browser.turns()]);
        let mut kept = self.apps.keep_open();
        kept.extend(screens.map(ade_turns::Turns::keep));
        kept
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        let is_open = |screens: &Screens| {
            screens.computer.status().is_open() || !screens.browser.tabs().is_empty()
        };
        self.screens.as_ref().is_some_and(is_open) || !self.apps.opened().is_empty()
    }
}

impl Machine for Stage {
    fn tool(&self, prompt: &Prompt, facts: &Facts) -> ade_tools::Result<Option<Function>> {
        match self.computer() {
            Some(computer) => computer.tool(prompt, facts),
            None => Ok(None),
        }
    }

    fn closing_tool(&self, prompt: &Prompt, facts: &Facts) -> ade_tools::Result<Option<Function>> {
        closing::declare(self, prompt, facts).map(Some)
    }

    fn toolkit_sets(&self) -> Vec<ToolKitSet> {
        let browser = self.browser().map(|browser| browser.shelf().clone());
        browser
            .into_iter()
            .chain([self.apps.shelf().clone()])
            .collect()
    }

    fn isolated(&self) -> Arc<dyn Machine> {
        self.beside(self.apps.isolated())
    }

    fn for_subagent(&self) -> Arc<dyn Machine> {
        self.beside(self.apps.for_subagent())
    }

    fn keep_files_in(&self, history: History) {
        self.apps.keep_files_in(history);
    }

    fn enter(&self) -> Option<Box<dyn Entry>> {
        self.computer()?.enter()
    }
}
