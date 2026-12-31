use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SendError, Sender, channel};
use std::thread::{self, JoinHandle};

use rikka_sync::catch_panic;
use rikka_tool::Reply;
use rikka_types::CancelToken;

use crate::Told;

/// What a workshop knows how to do. It lives on the bench's thread and owns the documents.
pub trait Craft: Send + Sized + 'static {
    type Order: Send + 'static;

    /// What the workshop is called in its messages.
    const NAME: &'static str;

    /// Tells whoever watches that work on an order begins.
    fn begins(&self, order: &Self::Order);

    fn carry_out(&mut self, order: Self::Order) -> Told<Reply>;

    /// Tells whoever watches that the order is carried out, or refused.
    fn ends(&self, is_refused: bool);

    /// Looks whether another program wrote to the files.
    fn refresh(&mut self);

    /// Gives back what is held once no order can come any more.
    fn rest(self) {}
}

type Answering = Box<dyn FnOnce(Told<Reply>) + Send>;

enum Job<O> {
    Order { order: O, answer: Answering },
    Refresh,
}

/// A handle to the thread that carries out orders one after another. Dropping the last one waits
/// until the thread has ended.
pub struct Bench<O> {
    inner: Arc<Inner<O>>,
}

struct Inner<O> {
    name: &'static str,
    jobs: Option<Sender<Job<O>>>,
    thread: Option<JoinHandle<()>>,
    closing: CancelToken,
}

impl<O: Send + 'static> Bench<O> {
    /// Starts the thread. `make` is given a token that is cancelled when the last handle goes, for
    /// work too long to wait for.
    pub fn open<C: Craft<Order = O>>(make: impl FnOnce(CancelToken) -> C) -> io::Result<Bench<O>> {
        let (jobs, orders) = channel();
        let closing = CancelToken::new();
        let craft = make(closing.clone());
        let thread = thread::Builder::new()
            .name(C::NAME.to_owned())
            .spawn(move || work(craft, &orders))?;
        Ok(Bench {
            inner: Arc::new(Inner {
                name: C::NAME,
                jobs: Some(jobs),
                thread: Some(thread),
                closing,
            }),
        })
    }

    /// What makes the workshop look whether another program wrote to its files, for as long as
    /// the bench is there.
    pub fn refresher(&self) -> impl Fn() + Send + Sync + 'static {
        let bench = Arc::downgrade(&self.inner);
        move || {
            if let Some(jobs) = bench.upgrade().and_then(|bench| bench.jobs.clone()) {
                let _ = jobs.send(Job::Refresh);
            }
        }
    }

    /// Hands an order in. `answer` runs on the bench's thread, or at once when that has ended.
    pub fn order(&self, order: O, answer: impl FnOnce(Told<Reply>) + Send + 'static) {
        let job = Job::Order {
            order,
            answer: Box::new(answer),
        };
        let left = match &self.inner.jobs {
            Some(jobs) => jobs.send(job).err().map(|SendError(job)| job),
            None => Some(job),
        };
        if let Some(Job::Order { answer, .. }) = left {
            answer(Err(format!("the {} has closed", self.inner.name)));
        }
    }
}

impl<O> Clone for Bench<O> {
    fn clone(&self) -> Bench<O> {
        Bench {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<O> std::fmt::Debug for Bench<O> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Bench")
            .field("name", &self.inner.name)
            .finish_non_exhaustive()
    }
}

impl<O> Drop for Inner<O> {
    fn drop(&mut self) {
        self.closing.cancel();
        self.jobs = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!(name = self.name, "a workshop's thread panicked");
        }
    }
}

fn work<C: Craft>(mut craft: C, orders: &Receiver<Job<C::Order>>) {
    while let Ok(job) = orders.recv() {
        match job {
            Job::Order { order, answer } => {
                craft.begins(&order);
                let reply = guarded::<C, _>(|| craft.carry_out(order)).flatten();
                craft.ends(reply.is_err());
                answer(reply);
            }
            Job::Refresh => {
                if let Err(reason) = guarded::<C, _>(|| craft.refresh()) {
                    tracing::warn!(reason, "a workshop did not look at its files");
                }
            }
        }
    }
    craft.rest();
}

fn guarded<C: Craft, T>(work: impl FnOnce() -> T) -> Told<T> {
    let mut work = Some(work);
    let mut done = None;
    let caught = catch_panic(&mut || done = work.take().map(|work| work()));
    caught.ok().and(done).ok_or_else(|| {
        format!(
            "this failed inside the {}; read what is open again before going on",
            C::NAME
        )
    })
}
