use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SendError, Sender, channel};
use std::thread::{self, JoinHandle};

use modeler_assistant::Order;
use modeler_check::Finding;
use modeler_project::Project;
use modeler_view::Studio;
use rikka_rk3d::{Document, compare};
use rikka_tool::Reply;

use crate::activity::{Activity, Regard, Shown, Work};
use crate::difference::difference;
use crate::{Told, words};

type Answering = Box<dyn FnOnce(Told<Reply>) + Send>;

struct Job {
    order: Order,
    answer: Answering,
}

/// A handle to the thread that owns the model. Dropping the last one waits until the thread has
/// finished its orders and given the GPU back.
#[derive(Clone, Debug)]
pub struct Workshop {
    bench: Arc<Bench>,
}

#[derive(Debug)]
struct Bench {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the workshop's thread panicked");
        }
    }
}

type OpenStudio = Box<dyn FnOnce() -> Told<Studio> + Send>;

impl Workshop {
    /// Opens a workshop that keeps histories in `folder` and tells `watch` about everything that happens in it.
    pub fn open(
        folder: PathBuf,
        watch: impl Fn(Activity) + Send + 'static,
    ) -> std::io::Result<Workshop> {
        Workshop::with_studio(folder, watch, || Studio::open("rikka-modeler"))
    }

    pub fn with_studio(
        folder: PathBuf,
        watch: impl Fn(Activity) + Send + 'static,
        studio: impl FnOnce() -> Told<Studio> + Send + 'static,
    ) -> std::io::Result<Workshop> {
        let (jobs, orders) = channel();
        let desk = Desk {
            folder,
            project: None,
            studio: Opening::Closed(Box::new(studio)),
            findings: None,
            watch: Box::new(watch),
        };
        let thread = thread::Builder::new()
            .name("modeler-workshop".to_owned())
            .spawn(move || desk.work(&orders))?;
        Ok(Workshop {
            bench: Arc::new(Bench {
                jobs: Some(jobs),
                thread: Some(thread),
            }),
        })
    }

    /// Hands an order in. `answer` runs on the workshop's thread, or at once when that has ended.
    pub fn order(&self, order: Order, answer: impl FnOnce(Told<Reply>) + Send + 'static) {
        let job = Job {
            order,
            answer: Box::new(answer),
        };
        let left = match &self.bench.jobs {
            Some(jobs) => jobs.send(job).err().map(|SendError(job)| job),
            None => Some(job),
        };
        if let Some(job) = left {
            (job.answer)(Err("Modeler's workshop has closed".to_owned()));
        }
    }
}

fn guarded<T>(work: impl FnOnce() -> Told<T>) -> Told<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("this failed inside Modeler; the model is as it was".to_owned()))
}

enum Opening {
    Closed(OpenStudio),
    Open(Box<Studio>),
    Failed(String),
}

pub(crate) struct Desk {
    pub(crate) folder: PathBuf,
    project: Option<Project>,
    studio: Opening,
    findings: Option<(Arc<Document>, Arc<[Finding]>)>,
    watch: Box<dyn Fn(Activity) + Send>,
}

impl Desk {
    fn work(mut self, orders: &Receiver<Job>) {
        while let Ok(Job { order, answer }) = orders.recv() {
            self.tell(Activity::Begins(Work::of(&order)));
            let reply = guarded(|| self.carry_out(order));
            let reply = match guarded(|| self.write()) {
                Ok(()) => reply,
                Err(reason) => {
                    let note = format!("\nThe file does not hold this yet: {reason}.");
                    self.tell(Activity::Unwritten(reason));
                    reply.map(|reply| reply.appended(&note))
                }
            };
            self.tell(Activity::Ends {
                is_refused: reply.is_err(),
            });
            answer(reply);
        }
    }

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
        self.show();
        Ok(())
    }

    fn carry_out(&mut self, order: Order) -> Told<Reply> {
        match order {
            Order::Model(order) => self.describe(&order),
            Order::Measure(order) => self.measure(&order),
            Order::View(order) => self.view(&order),
            Order::Check(order) => self.check(order),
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
        self.findings = None;
        self.show();
    }

    pub(crate) fn turn_to(&mut self, path: &Path) -> Told<()> {
        const NAME: &str = "Opened";
        match &mut self.project {
            Some(project) => {
                project.turn_to(path, NAME).map_err(words)?;
                self.findings = None;
                self.show();
            }
            None => {
                let project = Project::open(path, NAME, &self.folder).map_err(words)?;
                self.replace(project);
            }
        }
        Ok(())
    }

    pub(crate) fn document(&self) -> Told<Arc<Document>> {
        self.project().map(|project| Arc::clone(project.document()))
    }

    pub(crate) fn studio(&mut self) -> Told<&mut Studio> {
        if let Opening::Closed(_) = self.studio {
            let waiting = Opening::Failed("the GPU is being opened".to_owned());
            if let Opening::Closed(open) = std::mem::replace(&mut self.studio, waiting) {
                self.studio = match open() {
                    Ok(studio) => Opening::Open(Box::new(studio)),
                    Err(reason) => Opening::Failed(reason),
                };
            }
        }
        match &mut self.studio {
            Opening::Open(studio) => Ok(studio),
            Opening::Failed(reason) => Err(format!("no GPU to draw with: {reason}")),
            Opening::Closed(_) => Err("no GPU to draw with".to_owned()),
        }
    }

    pub(crate) fn findings(&mut self) -> Told<Arc<[Finding]>> {
        let document = self.document()?;
        if let Some((known, findings)) = &self.findings
            && Arc::ptr_eq(known, &document)
        {
            return Ok(Arc::clone(findings));
        }
        let findings = modeler_check::check(&document, &modeler_check::Asked::default());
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
        for note in modeler_edit::rebuild(&mut document)? {
            tracing::warn!(%note, "a modifier fell short");
        }
        for source in sources {
            rikka_surface_paint::carry(source, &mut document).map_err(words)?;
        }
        if document.owners().any(|owner| {
            let materials = document.materials_of(&owner);
            materials.is_some_and(|held| held.materials.values().any(|one| one.paint.is_some()))
        }) {
            modeler_edit::bake(&mut document, self.studio()?.compute())?;
        }
        Ok(document)
    }
}
