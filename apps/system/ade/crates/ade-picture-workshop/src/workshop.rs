use std::path::PathBuf;

use ade_bench::{Bench, Craft};
use ade_picture_tools::Order;
use rikka_image_edit::Imaging;
use rikka_tool::Reply;

use crate::Told;
use crate::activity::{Activity, Work};
use crate::desk::Desk;

/// A handle to the thread that owns the pictures. Dropping the last one waits until the thread
/// has finished its orders and given the GPU back.
#[derive(Clone, Debug)]
pub struct Workshop {
    bench: Bench<Order>,
}

impl Workshop {
    /// Opens a workshop that keeps its working files in `folder`, draws with what `imaging`
    /// gives at the first order, and tells `watch` about everything that happens in it.
    pub fn open(
        folder: PathBuf,
        watch: impl Fn(Activity) + Send + 'static,
        imaging: impl FnOnce() -> Told<Imaging> + Send + 'static,
    ) -> std::io::Result<Workshop> {
        let bench = Bench::open(|_| Desk::new(folder, Box::new(watch), imaging))?;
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

    const NAME: &'static str = "picture workshop";

    fn begins(&self, order: &Order) {
        self.tell(Activity::Begins(Work::of(order)));
    }

    fn carry_out(&mut self, order: Order) -> Told<Reply> {
        self.serve(order)
    }

    fn ends(&self, is_refused: bool) {
        self.tell(Activity::Ends { is_refused });
    }

    fn refresh(&mut self) {
        self.look_outside();
    }

    fn rest(self) {
        drop(self.pictures);
        self.engine.rest();
    }
}
