use std::path::{Path, PathBuf};
use std::sync::Arc;

use ade_bench::{Bench, Craft, Engine, with_news};
use ade_model_check::Finding;
use ade_model_edit::picture;
use ade_model_project::Project;
use ade_model_tools::Order;
use ade_model_view::Studio;
use rikka_format::display_file_name;
use rikka_fs::Stamp;
use rikka_rk3d::{Document, compare};
use rikka_tool::Reply;

use crate::activity::{Activity, Regard, Shown, Work};
use crate::difference::difference;
use crate::links::Links;
use crate::{Told, listed, words};

const REOPENED: &str = "The model's file changed outside this workshop since your last call: the person worked on it, or went back in the conversation. Read the model again.";

/// A handle to the thread that owns the model. Dropping the last one waits until the thread has
/// finished its orders and given the GPU back.
#[derive(Clone, Debug)]
pub struct Workshop {
    bench: Bench<Order>,
}

impl Workshop {
    /// Opens a workshop that keeps histories in `folder` and tells `watch` about everything that happens in it.
    pub fn open(
        folder: PathBuf,
        watch: impl Fn(Activity) + Send + 'static,
    ) -> std::io::Result<Workshop> {
        Workshop::with_studio(folder, watch, || Studio::open("rikka-ade-studio"))
    }

    pub fn with_studio(
        folder: PathBuf,
        watch: impl Fn(Activity) + Send + 'static,
        studio: impl FnOnce() -> Told<Studio> + Send + 'static,
    ) -> std::io::Result<Workshop> {
        let bench = Bench::open(|_| Desk {
            folder,
            project: None,
            studio: Engine::new(studio),
            findings: None,
            written: None,
            links: Links::default(),
            news: Vec::new(),
            watch: Box::new(watch),
        })?;
        Ok(Workshop { bench })
    }

    /// What makes the workshop look whether another program wrote to its files, for as long as
    /// the workshop is open.
    pub fn refresher(&self) -> impl Fn() + Send + Sync + 'static {
        self.bench.refresher()
    }

    /// Hands an order in. `answer` runs on the workshop's thread, or at once when that has ended.
    pub fn order(&self, order: Order, answer: impl FnOnce(Told<Reply>) + Send + 'static) {
        self.bench.order(order, answer);
    }
}

impl Craft for Desk {
    type Order = Order;

    const NAME: &'static str = "Modeler workshop";

    fn begins(&self, order: &Order) {
        self.tell(Activity::Begins(Work::of(order)));
    }

    fn carry_out(&mut self, order: Order) -> Told<Reply> {
        let reply = self.answer(order);
        let Err(reason) = self.write() else {
            return reply;
        };
        let note = format!("\nThe file does not hold this yet: {reason}.");
        self.tell(Activity::Unwritten(reason));
        reply.map(|reply| reply.appended(&note))
    }

    fn ends(&self, is_refused: bool) {
        self.tell(Activity::Ends { is_refused });
    }

    /// Shows what another program wrote, and leaves telling the agent to its next order.
    fn refresh(&mut self) {
        if let Err(reason) = self.look_outside() {
            tracing::debug!(%reason, "the model is not read again yet");
        }
    }
}

fn refused(error: ade_model_project::Error) -> String {
    match &error {
        ade_model_project::Error::Document(cause) if cause.is_damage() => {
            format!("{error}; `salvage` opens what is left of the file")
        }
        _ => words(error),
    }
}

pub(crate) struct Desk {
    pub(crate) folder: PathBuf,
    project: Option<Project>,
    studio: Engine<Studio>,
    findings: Option<(Arc<Document>, Arc<[Finding]>)>,
    /// The model's file as it was last read or written here.
    written: Option<Stamp>,
    pub(crate) links: Links,
    /// What changed outside since the last order.
    news: Vec<String>,
    watch: Box<dyn Fn(Activity) + Send>,
}

impl Desk {
    pub(crate) fn tell(&self, activity: Activity) {
        (self.watch)(activity);
    }

    fn write(&mut self) -> Told<()> {
        let Some(project) = &mut self.project else {
            return Ok(());
        };
        if project.path().is_none() || !project.is_modified() {
            return Ok(());
        }
        project.save(None, false).map_err(words)?;
        self.stamp();
        self.show();
        Ok(())
    }

    pub(crate) fn stamp(&mut self) {
        let path = self.project.as_ref().and_then(Project::path);
        self.written = path.and_then(stamp);
    }

    fn read_again(&mut self) -> Told<()> {
        let Some(project) = &self.project else {
            return Ok(());
        };
        let Some(path) = project.path().map(Path::to_path_buf) else {
            return Ok(());
        };
        let now = stamp(&path);
        if now == self.written || now.is_none() || project.is_modified() {
            return Ok(());
        }
        self.turn_to(&path)?;
        self.news.push(REOPENED.to_owned());
        Ok(())
    }

    /// Takes the images over again whose layered files were painted on.
    fn take_linked(&mut self) -> Told<()> {
        let changed = self.links.changed();
        if changed.is_empty() {
            return Ok(());
        }
        let before = self.document()?;
        let mut document = (*before).clone();
        let mut taken = Vec::new();
        for (image, file, stamp) in changed {
            let Some(held) = document.image_mut(&image) else {
                self.links.forget(&image);
                continue;
            };
            *held = picture(&held.name, &file)?;
            taken.push((image, file, stamp));
        }
        let names = listed(taken.iter().map(|(_, file, _)| display_file_name(file)));
        let is_changed = !taken.is_empty()
            && self
                .keep(&format!("Painted {names}"), document, &[&before])?
                .is_some();
        for (image, _, stamp) in &taken {
            self.links.took(image, *stamp);
        }
        if is_changed {
            self.write()?;
            self.news
                .push(format!("{names} changed, and the model shows it."));
        }
        Ok(())
    }

    fn look_outside(&mut self) -> Told<()> {
        self.read_again()?;
        self.take_linked()
    }

    fn answer(&mut self, order: Order) -> Told<Reply> {
        if !matches!(order, Order::New(_) | Order::Open(_)) {
            self.look_outside()?;
        }
        let news = std::mem::take(&mut self.news);
        let reply = self.serve(order);
        let news = (!news.is_empty()).then(|| news.join("\n"));
        with_news(news.as_deref(), reply)
    }

    fn serve(&mut self, order: Order) -> Told<Reply> {
        match order {
            Order::Model(order) => self.describe(&order),
            Order::Measure(order) => self.measure(&order),
            Order::View(order) => self.view(&order),
            Order::Check(order) => self.check(order),
            Order::Wear(order) => self.wear(&order),
            Order::Edit(order) => self.edit(*order),
            Order::Reference(order) => self.hang(order),
            Order::History(order) => self.travel(order),
            Order::New(order) => self.begin(&order),
            Order::Open(order) => self.take(&order),
            Order::Save(order) => self.save(&order),
            Order::Export(order) => self.export(&order),
        }
    }

    pub(crate) fn project(&self) -> Told<&Project> {
        self.project
            .as_ref()
            .ok_or_else(|| "no model is open; start with New or Open".to_owned())
    }

    pub(crate) fn project_mut(&mut self) -> Told<&mut Project> {
        self.project
            .as_mut()
            .ok_or_else(|| "no model is open; start with New or Open".to_owned())
    }

    pub(crate) fn is_modified(&self) -> bool {
        self.project.as_ref().is_some_and(Project::is_modified)
    }

    pub(crate) fn replace(&mut self, project: Project) {
        self.project = Some(project);
        self.begin_anew();
    }

    fn begin_anew(&mut self) {
        if let Some(project) = &self.project {
            self.links = Links::open(&self.folder, project.document().info.id);
        }
        self.stamp();
        self.findings = None;
        self.show();
    }

    pub(crate) fn turn_to(&mut self, path: &Path) -> Told<()> {
        const NAME: &str = "Opened";
        match &mut self.project {
            Some(project) => project.turn_to(path, NAME).map_err(refused)?,
            None => {
                let project = Project::open(path, NAME, &self.folder).map_err(refused)?;
                self.project = Some(project);
            }
        }
        self.begin_anew();
        Ok(())
    }

    pub(crate) fn turn_to_remains(&mut self, path: &Path) -> Told<Vec<String>> {
        const NAME: &str = "Salvaged";
        let lost = match &mut self.project {
            Some(project) => project.turn_to_remains(path, NAME).map_err(words)?,
            None => {
                let (project, lost) = Project::salvage(path, NAME, &self.folder).map_err(words)?;
                self.project = Some(project);
                lost
            }
        };
        self.begin_anew();
        Ok(lost)
    }

    pub(crate) fn document(&self) -> Told<Arc<Document>> {
        self.project().map(|project| Arc::clone(project.document()))
    }

    pub(crate) fn studio(&mut self) -> Told<&mut Studio> {
        self.studio.get()
    }

    pub(crate) fn findings(&mut self) -> Told<Arc<[Finding]>> {
        let document = self.document()?;
        if let Some((known, findings)) = &self.findings
            && Arc::ptr_eq(known, &document)
        {
            return Ok(Arc::clone(findings));
        }
        let findings = ade_model_check::check(&document, &ade_model_check::Asked::default());
        let findings: Arc<[Finding]> = findings.into();
        self.findings = Some((document, Arc::clone(&findings)));
        Ok(findings)
    }

    pub(crate) fn show(&self) {
        self.show_changed(None);
    }

    fn show_changed(&self, changed: Option<Regard>) {
        let Some(project) = &self.project else {
            return;
        };
        let shown = Shown {
            document: Arc::clone(project.document()),
            path: project.path().map(Path::to_path_buf),
            painted: self.links.files(),
            is_modified: project.is_modified(),
        };
        self.tell(Activity::Stands { shown, changed });
    }

    pub(crate) fn keep(
        &mut self,
        name: &str,
        document: Document,
        sources: &[&Document],
    ) -> Told<Option<String>> {
        let before = self.document()?;
        let document = self.finished(sources, document)?;
        let project = self.project_mut()?;
        let references = (**project.references()).clone();
        if !project.change(name, document, references).map_err(words)? {
            return Ok(None);
        }
        let after = self.document()?;
        let changes = compare(&before, &after).map_err(words)?;
        self.show_changed(Regard::changes(&before, &after, &changes));
        Ok(Some(difference(&before, &after, &changes)))
    }

    fn finished(&mut self, sources: &[&Document], mut document: Document) -> Told<Document> {
        for note in ade_model_edit::rebuild(&mut document)? {
            tracing::warn!(%note, "a modifier fell short");
        }
        for source in sources {
            rikka_surface_paint::carry(source, &mut document).map_err(words)?;
        }
        if document.owners().any(|owner| {
            let materials = document.materials_of(&owner);
            materials.is_some_and(|held| held.materials.values().any(|one| one.paint.is_some()))
        }) {
            ade_model_edit::bake(&mut document, self.studio()?.compute())?;
        }
        Ok(document)
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    Stamp::of(path).ok().flatten()
}
