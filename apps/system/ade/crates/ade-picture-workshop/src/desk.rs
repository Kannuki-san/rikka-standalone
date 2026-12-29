use std::path::PathBuf;

use ade_bench::{Engine, with_news};
use ade_picture_tools::{KIT, Order, Rect, Request};
use ade_works::Works;
use rikka_image_edit::Imaging;
use rikka_tool::Reply;

use crate::Told;
use crate::activity::{Activity, Shown};
use crate::held::Held;

pub(crate) struct Desk {
    pub(crate) works: Works,
    pub(crate) pictures: Vec<Held>,
    pub(crate) active: usize,
    /// Whoever watches sees a material instead of the active picture.
    shows_material: bool,
    pub(crate) engine: Engine<Imaging>,
    watch: Box<dyn Fn(Activity) + Send>,
}

pub(crate) fn exposed_tool(tool: &str) -> String {
    rikka_assist::exposed(KIT.name(), tool)
}

impl Desk {
    pub(crate) fn new(
        folder: PathBuf,
        watch: Box<dyn Fn(Activity) + Send>,
        imaging: impl FnOnce() -> Told<Imaging> + Send + 'static,
    ) -> Desk {
        Desk {
            works: Works::new(folder),
            pictures: Vec::new(),
            active: 0,
            shows_material: false,
            engine: Engine::new(imaging),
            watch,
        }
    }

    pub(crate) fn tell(&self, activity: Activity) {
        (self.watch)(activity);
    }

    pub(crate) fn serve(&mut self, order: Order) -> Told<Reply> {
        let Order { document, request } = order;
        match request {
            Request::Fonts(search) => {
                return rikka_assist_fonts::listed(search.as_deref()).map(Reply::new);
            }
            Request::Open(path) => return self.take(&path),
            Request::New(order) => return self.begin(&order),
            Request::Material(order) => return self.material(&order),
            _ => {}
        }
        let index = self.find(document.as_deref())?;
        let news = self.catch_up(index)?;
        let reply = match request {
            Request::Document => Ok(self.describe(index)),
            Request::View(order) => self.view(index, &order),
            Request::Measure(order) => self.measure(index, order),
            Request::History(order) => self.travel(index, order),
            Request::Save(order) => self.save(index, &order),
            Request::Edit(order) => self.edit(index, order),
            Request::Close => self.close(index),
            Request::Open(_) | Request::New(_) | Request::Material(_) | Request::Fonts(_) => {
                Err("this needs no open picture".to_owned())
            }
        };
        with_news(news.as_deref(), reply)
    }

    fn catch_up(&mut self, index: usize) -> Told<Option<String>> {
        let imaging = self.imaging()?;
        let was_shown = self.active == index && !self.shows_material;
        self.active = index;
        let is_other = self.pictures[index].catch_up(&imaging)?;
        if is_other || !was_shown {
            self.show(None);
        }
        let has_news = std::mem::take(&mut self.pictures[index].has_news);
        Ok(has_news.then(|| {
            format!(
                "\"{}\" changed outside this workshop since your last call: the person worked on it, or went back in the conversation. It was read again, and its earlier history is gone.",
                self.handle(index)
            )
        }))
    }

    /// Shows what another program wrote, and leaves telling the agent to its next order.
    pub(crate) fn look_outside(&mut self) {
        if self.pictures.is_empty() {
            return;
        }
        let Ok(imaging) = self.imaging() else {
            return;
        };
        for index in 0..self.pictures.len() {
            match self.pictures[index].catch_up(&imaging) {
                Ok(true) if index == self.active => self.show(None),
                Ok(_) => {}
                Err(reason) => tracing::debug!(%reason, "a working file is not read again yet"),
            }
        }
    }

    pub(crate) fn imaging(&mut self) -> Told<Imaging> {
        self.engine.get().cloned()
    }

    /// Shows the picture the agent works on, with the part the last change reached.
    pub(crate) fn show(&mut self, changed: Option<Rect>) {
        self.shows_material = false;
        let Some(held) = self.pictures.get(self.active) else {
            return self.tell(Activity::Empties);
        };
        match held.composite() {
            Ok(picture) => self.tell(Activity::Stands(Shown {
                name: self.handle(self.active),
                picture,
                file: held.file.path().to_path_buf(),
                is_written: held.file.is_written(),
                unwritten: held.file.unwritten().map(str::to_owned),
                changed,
            })),
            Err(reason) => tracing::warn!(reason, "the picture cannot be shown"),
        }
    }

    /// Shows a material until the agent turns to a picture again.
    pub(crate) fn show_material(&mut self, shown: Shown) {
        self.shows_material = true;
        self.tell(Activity::Stands(shown));
    }

    /// Writes the working file, and answers what the agent has to hear of it.
    pub(crate) fn keep(&mut self, index: usize) -> Option<String> {
        self.pictures[index].keep(&self.works)
    }

    pub(crate) fn hold(&mut self, held: Held) -> usize {
        self.pictures.push(held);
        self.active = self.pictures.len() - 1;
        self.active
    }

    pub(crate) fn handles(&self) -> Vec<String> {
        rikka_assist::handles(self.pictures.iter().map(|held| held.name.clone()))
    }

    pub(crate) fn handle(&self, index: usize) -> String {
        self.handles().swap_remove(index)
    }

    fn find(&self, name: Option<&str>) -> Told<usize> {
        if self.pictures.is_empty() {
            return Err(format!(
                "no picture is open; start with {} or {}",
                exposed_tool("Open"),
                exposed_tool("New")
            ));
        }
        let Some(name) = name else {
            return Ok(self.active);
        };
        let handles = self.handles();
        let quoted = || handles.iter().map(|handle| format!("\"{handle}\""));
        handles
            .iter()
            .position(|handle| handle == name)
            .ok_or_else(|| {
                let open = quoted().collect::<Vec<String>>().join(", ");
                format!("there is no picture \"{name}\"; open are {open}")
            })
    }
}
