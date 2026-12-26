use std::io::{Read, Seek, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, OnceLock};

use rikka_nt_shared::{
    Condvar, Descriptor, Host, Mutex, Private, Server, leave_files, on_server, prepare, share_files,
};
use rustix::fs::MemfdFlags;

struct Nobody;

impl Host for Nobody {
    fn connected(&mut self, _server: &mut Server, _stream: UnixStream) {}

    fn left(&mut self, _server: &mut Server, _process: u32, status: i32) {
        assert_eq!(status, 0);
        if let Some(ending) = ENDING.get() {
            *ending.has_begun.lock() = true;
            ending.begun.notify_all();
            drop(ending.held.lock());
        }
    }

    fn stays(&self) -> bool {
        false
    }
}

#[derive(Default)]
struct Ending {
    has_begun: Mutex<bool>,
    begun: Condvar,
    held: Mutex<()>,
}

static ENDING: OnceLock<&'static Ending> = OnceLock::new();

struct Shared {
    file: Mutex<Option<Arc<Descriptor>>>,
    is_read: Mutex<bool>,
    changed: Condvar,
}

fn text_of(file: &Descriptor) -> String {
    let mut file = std::fs::File::from(file.as_fd().try_clone_to_owned().expect("file is open"));
    let mut text = String::new();
    file.rewind().expect("file can be read again");
    file.read_to_string(&mut text).expect("file is text");
    text
}

fn written(text: &str) -> Descriptor {
    let file = rustix::fs::memfd_create("test", MemfdFlags::CLOEXEC).expect("memory is there");
    let mut file = std::fs::File::from(file);
    file.write_all(text.as_bytes())
        .expect("file can be written");
    Descriptor::new(file.into())
}

fn session(first: fn(&Shared), second: fn(&Shared)) {
    prepare();
    let _shared = Private::leave();
    let shared: &Shared = Box::leak(Box::new(Shared {
        file: Mutex::new(None),
        is_read: Mutex::new(false),
        changed: Condvar::new(),
    }));
    let run = |body: fn(&Shared)| {
        move || {
            share_files().expect("thread starts");
            body(shared);
            unsafe { libc::_exit(0) }
        }
    };
    let mut server = Server::new().expect("files can be opened");
    server.split(&[], run(first)).expect("process splits");
    server.split(&[], run(second)).expect("process splits");
    server.serve(None, &mut Nobody).expect("server runs");
}

fn read_file(shared: &Shared) {
    let file = shared
        .changed
        .wait_while(shared.file.lock(), |file| file.is_none())
        .take()
        .expect("file was made");
    assert_eq!(text_of(&file), "hello");
    *shared.is_read.lock() = true;
    shared.changed.notify_all();
}

#[test]
fn a_process_gets_files_from_their_maker() {
    session(
        |shared| {
            *shared.file.lock() = Some(Arc::new(written("hello")));
            shared.changed.notify_all();
            let read = shared.is_read.lock();
            drop(shared.changed.wait_while(read, |is_read| !*is_read));
        },
        read_file,
    );
}

#[test]
fn files_outlive_their_maker() {
    session(
        |shared| {
            let file = Arc::new(written("hello"));
            let kept = file.clone();
            leave_files();
            drop(kept);
            *shared.file.lock() = Some(file);
            shared.changed.notify_all();
        },
        read_file,
    );
}

#[test]
fn the_server_works_for_processes() {
    session(
        |_| {
            let process = on_server(|_| std::process::id()).expect("server answers");
            assert_ne!(process, std::process::id());
        },
        |_| {},
    );
}

#[test]
fn files_can_be_had_while_the_server_waits_for_a_lock() {
    prepare();
    let _shared = Private::leave();
    let _ = ENDING.set(Box::leak(Box::default()));
    session(
        |shared| {
            let file = Arc::new(written("hello"));
            leave_files();
            let read = shared.is_read.lock();
            *shared.file.lock() = Some(file);
            shared.changed.notify_all();
            drop(shared.changed.wait_while(read, |is_read| !*is_read));
        },
        |shared| {
            let ending = ENDING.get().expect("it was made before");
            let held = ending.held.lock();
            let file = shared
                .changed
                .wait_while(shared.file.lock(), |file| file.is_none())
                .take()
                .expect("file was made");
            *shared.is_read.lock() = true;
            shared.changed.notify_all();
            let has_begun = ending.has_begun.lock();
            drop(ending.begun.wait_while(has_begun, |has_begun| !*has_begun));
            assert_eq!(text_of(&file), "hello");
            drop(held);
        },
    );
}

#[test]
fn the_server_closes_what_all_let_go_of() {
    fn open_files() -> usize {
        on_server(|_| std::fs::read_dir("/proc/self/fd").map_or(0, Iterator::count))
            .expect("server answers")
    }
    session(
        |_| {
            let before = open_files();
            for _ in 0..100 {
                let file = on_server(|server| {
                    let file = rustix::fs::memfd_create("test", MemfdFlags::CLOEXEC)?;
                    server.share(file)
                });
                drop(file.expect("server answers").expect("file can be shared"));
            }
            assert!(open_files() < before + 10);
        },
        |_| {},
    );
}

#[test]
fn files_that_go_along_leave_the_server() {
    prepare();
    let _shared = Private::leave();
    let (reader, writer) = rustix::pipe::pipe().expect("a pipe");
    let writer: &Descriptor = Box::leak(Box::new(Descriptor::new(writer)));
    let mut server = Server::new().expect("files can be opened");
    let write = move || {
        share_files().expect("thread starts");
        rustix::io::write(writer, b"done").expect("the file came along");
        unsafe { libc::_exit(0) }
    };
    let split = server.split(&[writer.carried()], write);
    split.expect("process splits");
    let mut text = String::new();
    let mut reader = std::fs::File::from(reader);
    reader.read_to_string(&mut text).expect("the pipe ends");
    assert_eq!(text, "done");
    server.serve(None, &mut Nobody).expect("server runs");
}
