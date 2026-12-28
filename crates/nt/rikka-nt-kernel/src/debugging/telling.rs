use std::sync::Arc;

use rikka_nt_abi::layout::teb;
use rikka_nt_abi::{ClientId, Context, ExceptionRecord, NtStatus};
use rikka_nt_shared::Private;

use super::news::{Module, News, Report};
use crate::cpu::{User, exposing};
use crate::memory::MappedImage;
use crate::process::Process;
use crate::thread::{Thread, current_thread_id};

fn tell(process: &Process, client: ClientId, news: News) -> Option<NtStatus> {
    let _shared = Private::leave();
    loop {
        let debugger = process.debugged.debugger()?;
        let report = Arc::new(Report::new(client, news.clone(), None));
        let others = process.freeze_others();
        debugger.post([report.clone()]);
        let answer = report.wait();
        for thread in others {
            thread.thaw();
        }
        if answer != NtStatus::DBG_REPLY_LATER {
            return Some(answer);
        }
        if let Ok(thread) = process.threads.current() {
            thread.wait_until_resumed();
        }
    }
}

fn told_thread(process: &Process) -> Option<Arc<Thread>> {
    process.debugged.debugger()?;
    let thread = process.threads.current().ok()?;
    (!thread.is_hidden_from_debugger()).then_some(thread)
}

pub(crate) fn tell_exception(
    record: &ExceptionRecord,
    context: &mut Context,
    is_first_chance: bool,
) -> bool {
    let process = Process::current();
    let Some(thread) = told_thread(process) else {
        return false;
    };
    let news = News::Exception {
        record: *record,
        is_first_chance,
    };
    let mut answer = None;
    thread.expose(context, None, || {
        answer = tell(process, thread.client, news)
    });
    answer.is_some_and(NtStatus::is_success)
}

pub(super) fn program_of(process: &Process) -> Module {
    Module::mapped(process.image_base, process.program.path().to_owned(), 0)
}

pub(super) fn modules_of(process: &Process) -> Vec<Module> {
    let images = process.memory.images();
    let others = images
        .into_iter()
        .filter(|image| image.base as u64 != process.image_base);
    others
        .map(|MappedImage { base, path }| Module::mapped(base as u64, path, 0))
        .collect()
}

fn name_field(thread: &Thread) -> u64 {
    thread.teb + teb::ARBITRARY_USER_POINTER as u64
}

fn name_library(thread: &Thread, module: &mut Module) -> Result<(), NtStatus> {
    let name = module.path.file_name().unwrap_or_default();
    let name = format!("{}\0", name.to_string_lossy());
    let buffer = thread.teb + teb::STATIC_UNICODE_BUFFER as u64;
    User::<u8>::new(buffer).write_all(&crate::text::to_utf16_bytes(&name))?;
    module.name = name_field(thread);
    User::new(module.name).write(buffer)
}

pub(crate) fn tell_start(context: &mut Context) {
    let process = Process::current();
    let Ok(thread) = process.threads.current() else {
        return;
    };
    if told_thread(process).is_none() || thread.announce() {
        return;
    }
    thread.expose(context, None, || {
        if process.debugged.tells_start() {
            let news = News::ProcessStarted {
                process: Process::current_shared(),
                thread: thread.clone(),
                program: program_of(process),
            };
            tell(process, thread.client, news);
            for mut module in modules_of(process) {
                if let Err(status) = name_library(&thread, &mut module) {
                    tracing::warn!(%status, "failed to name library for debugger");
                }
                tell(process, thread.client, News::Loaded(module));
            }
            let _ = User::new(name_field(&thread)).write(0u64);
        } else {
            tell(process, thread.client, News::ThreadStarted(thread.clone()));
        }
    });
}

pub(crate) fn tell_thread_end(thread: &Thread) {
    let process = Process::current();
    let is_told = process.debugged.debugger().is_some() && !thread.is_hidden_from_debugger();
    if !is_told || !thread.forget_announcement() {
        return;
    }
    let news = if process.threads.len() > 1 {
        News::ThreadEnded(thread.exit_status())
    } else if process.debugged.tells_end() {
        News::ProcessEnded(thread.exit_status())
    } else {
        return;
    };
    exposing(|| {
        tell(process, thread.client, news);
    });
}

pub(crate) fn tell_end(process: &Process, status: NtStatus) {
    if process.debugged.debugger().is_none() || !process.debugged.tells_end() {
        return;
    }
    let threads = process.threads.all();
    let own = current_thread_id();
    let thread = threads
        .iter()
        .find(|thread| thread.id() == own)
        .or(threads.first());
    let client = thread.map_or(
        ClientId {
            process: process.id().into(),
            thread: 0,
        },
        |thread| thread.client,
    );
    exposing(|| {
        tell(process, client, News::ProcessEnded(status.0));
    });
}

pub(crate) fn tell_loaded(base: u64, image: &crate::images::LoadedImage) {
    let process = Process::current();
    if let Some(thread) = told_thread(process) {
        let module = Module::mapped(base, image.path().to_owned(), name_field(&thread));
        exposing(|| {
            tell(process, thread.client, News::Loaded(module));
        });
    }
}

pub(crate) fn tell_unloaded(base: u64) {
    let process = Process::current();
    if let Some(thread) = told_thread(process) {
        exposing(|| {
            tell(process, thread.client, News::Unloaded(base));
        });
    }
}
