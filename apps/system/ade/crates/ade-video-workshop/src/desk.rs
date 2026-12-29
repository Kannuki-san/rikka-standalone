use std::path::PathBuf;
use std::sync::Arc;

use ade_bench::{Engine, with_news};
use ade_video_tools::{Clock, KIT, Order};
use ade_works::Works;
use rikka_image_edit::Imaging;
use rikka_tool::{Progress, Reply};
use rikka_types::CancelToken;
use rikka_video_analysis::Analyses;

use crate::Told;
use crate::activity::{Activity, Shown};
use crate::held::Held;
use crate::workshop::Folders;

pub(crate) struct Desk {
    pub(crate) works: Works,
    watch: Box<dyn Fn(Activity) + Send>,
    pub(crate) closing: CancelToken,
    held: Option<Held>,
    /// The working file was read again since the last order.
    has_news: bool,
    engine: Engine<Imaging>,
    analyses_folder: Option<PathBuf>,
    analyses: Option<Arc<Analyses>>,
}

pub(crate) fn exposed_tool(tool: &str) -> String {
    rikka_assist::exposed(KIT.name(), tool)
}

impl Desk {
    pub(crate) fn new(
        folders: Folders,
        watch: Box<dyn Fn(Activity) + Send>,
        imaging: impl FnOnce() -> Told<Imaging> + Send + 'static,
        closing: CancelToken,
    ) -> Desk {
        Desk {
            works: Works::new(folders.works),
            watch,
            closing,
            held: None,
            has_news: false,
            engine: Engine::new(imaging),
            analyses_folder: folders.analyses,
            analyses: None,
        }
    }

    pub(crate) fn tell(&self, activity: Activity) {
        (self.watch)(activity);
    }

    pub(crate) fn serve(&mut self, order: Order, progress: &Progress) -> Told<Reply> {
        match order {
            Order::Fonts(search) => {
                return rikka_assist_fonts::listed(search.as_deref()).map(Reply::new);
            }
            Order::New(order) => return self.begin(&order),
            Order::Open(order) => return self.take(&order.path),
            _ => {}
        }
        let news = self.catch_up()?;
        let reply = match order {
            Order::Media(paths) => self.examine(&paths),
            Order::Shots(order) => self.find_shots(&order),
            Order::Listen(order) => self.listen(&order),
            Order::Project(order) => self.describe(&order),
            Order::View(order) => self.show_frames(&order),
            Order::Edit(order) => self.change(&order),
            Order::Show(order) => self.present(&order),
            Order::Subtitles(order) => self.write_subtitles(&order),
            Order::History(order) => self.travel(order),
            Order::Save(order) => self.save(&order),
            Order::Export(order) => self.export(&order, progress),
            Order::New(_) | Order::Open(_) | Order::Fonts(_) => {
                Err("this needs no open project".to_owned())
            }
        };
        with_news(news.as_deref(), reply)
    }

    fn catch_up(&mut self) -> Told<Option<String>> {
        self.read_again()?;
        let news = "The working file changed outside this workshop since your last call: the person worked on it, or went back in the conversation. Read the project again.";
        Ok(std::mem::take(&mut self.has_news).then(|| news.to_owned()))
    }

    fn read_again(&mut self) -> Told<()> {
        if let Some(held) = &mut self.held
            && held.catch_up()?
        {
            self.has_news = true;
            self.show(Vec::new());
        }
        Ok(())
    }

    /// Shows what another program wrote, and leaves telling the agent to its next order.
    pub(crate) fn look_outside(&mut self) {
        if let Err(reason) = self.read_again() {
            tracing::debug!(%reason, "the working file is not read again yet");
        }
    }

    pub(crate) fn hold(&mut self, held: Held) {
        self.has_news = false;
        self.held = Some(held);
    }

    pub(crate) fn held(&self) -> Told<&Held> {
        self.held.as_ref().ok_or_else(nothing_open)
    }

    pub(crate) fn held_mut(&mut self) -> Told<&mut Held> {
        self.held.as_mut().ok_or_else(nothing_open)
    }

    pub(crate) fn clock(&self) -> Told<Clock> {
        let held = self.held()?;
        Ok(Clock::of_project(held.project(), held.frame))
    }

    pub(crate) fn imaging(&mut self) -> Told<Imaging> {
        self.engine.get().cloned()
    }

    pub(crate) fn analyses(&mut self) -> Told<Arc<Analyses>> {
        if let Some(analyses) = &self.analyses {
            return Ok(Arc::clone(analyses));
        }
        let analyses = Analyses::new(self.analyses_folder.clone())
            .map(Arc::new)
            .map_err(|error| format!("footage cannot be studied on this machine: {error}"))?;
        self.analyses = Some(Arc::clone(&analyses));
        Ok(analyses)
    }

    pub(crate) fn show(&self, changed: Vec<i64>) {
        if let Some(held) = &self.held {
            self.tell(Activity::Stands(Shown {
                name: held.name.clone(),
                project: Arc::clone(held.project()),
                file: held.file.path().to_path_buf(),
                is_written: held.file.is_written(),
                unwritten: held.file.unwritten().map(str::to_owned),
                frame: held.frame,
                changed,
            }));
        }
    }

    /// Writes the working file, and answers what the agent has to hear of it.
    pub(crate) fn keep(&mut self) -> Option<String> {
        self.held.as_mut()?.keep(&self.works)
    }

    pub(crate) fn close(self) {
        drop(self.held);
        drop(self.analyses);
        self.engine.rest();
    }
}

fn nothing_open() -> String {
    format!(
        "no project is open; start with {} or {}",
        exposed_tool("New"),
        exposed_tool("Open")
    )
}
