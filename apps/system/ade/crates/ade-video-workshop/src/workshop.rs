use std::path::PathBuf;

use ade_bench::{Bench, Craft};
use ade_video_tools::Order;
use rikka_image_edit::Imaging;
use rikka_tool::{Progress, Reply};

use crate::Told;
use crate::activity::{Activity, Work};
use crate::desk::Desk;

/// Where a workshop keeps its files.
#[derive(Clone, Debug)]
pub struct Folders {
    /// The working files.
    pub works: PathBuf,
    /// What was learned about footage, to not study it twice.
    pub analyses: Option<PathBuf>,
}

/// A handle to the thread that owns the project. Dropping the last one ends an export that
/// still runs and waits until the thread has given the GPU back.
#[derive(Clone, Debug)]
pub struct Workshop {
    bench: Bench<(Order, Progress)>,
}

impl Workshop {
    /// Opens a workshop that draws with what `imaging` gives at the first order that needs it,
    /// and tells `watch` about everything that happens in it.
    pub fn open(
        folders: Folders,
        watch: impl Fn(Activity) + Send + Sync + 'static,
        imaging: impl FnOnce() -> Told<Imaging> + Send + 'static,
    ) -> std::io::Result<Workshop> {
        let bench = Bench::open(|closing| Desk::new(folders, Box::new(watch), imaging, closing))?;
        Ok(Workshop { bench })
    }

    /// What makes the workshop look whether another program wrote to its files, for as long as
    /// the workshop is open.
    pub fn refresher(&self) -> impl Fn() + Send + Sync + 'static {
        self.bench.refresher()
    }

    /// Hands an order in. `answer` runs on the workshop's thread, or at once when that has ended.
    pub fn order(
        &self,
        order: Order,
        progress: Progress,
        answer: impl FnOnce(Told<Reply>) + Send + 'static,
    ) {
        self.bench.order((order, progress), answer);
    }
}

impl Craft for Desk {
    type Order = (Order, Progress);

    const NAME: &'static str = "video workshop";

    fn begins(&self, (order, _): &(Order, Progress)) {
        self.tell(Activity::Begins(Work::of(order)));
    }

    fn carry_out(&mut self, (order, progress): (Order, Progress)) -> Told<Reply> {
        self.serve(order, &progress)
    }

    fn ends(&self, is_refused: bool) {
        self.tell(Activity::Ends { is_refused });
    }

    fn refresh(&mut self) {
        self.look_outside();
    }

    fn rest(self) {
        self.close();
    }
}
