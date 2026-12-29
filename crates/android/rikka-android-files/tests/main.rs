use std::fs::{self, File};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixDatagram;
use std::path::Path;

use rikka_android_files::{Folders, Owner, Rules, Subject, Wish, serve};

const APP: u32 = 10_001;
const OTHER: u32 = 10_002;
const ROOT: u64 = 1;

const LOOKUP: u32 = 1;
const MKDIR: u32 = 9;
const UNLINK: u32 = 10;
const RENAME: u32 = 12;
const OPEN: u32 = 14;
const READ: u32 = 15;
const WRITE: u32 = 16;
const INIT: u32 = 26;
const OPENDIR: u32 = 27;
const READDIR: u32 = 28;
const CREATE: u32 = 35;

struct OwnFiles;

fn package(user: u32) -> Option<Owner> {
    Some(Owner(format!("app.{user}")))
}

impl Rules for OwnFiles {
    fn allow(&self, user: u32, subject: Subject<'_>, wish: Wish) -> bool {
        let is_own = subject.owner == package(user).as_ref();
        subject.is_folder && wish != Wish::Write || wish == Wish::Create || is_own
    }

    fn package_of(&self, user: u32) -> Option<Owner> {
        package(user)
    }
}

struct Kernel {
    device: UnixDatagram,
    _folder: tempfile::TempDir,
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

impl Kernel {
    fn start() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["base", "music"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        let (device, theirs) = UnixDatagram::pair().unwrap();
        let folders = Folders::new(
            folder.path().join("base"),
            [("Music", folder.path().join("music"))],
        );
        serve(File::from(OwnedFd::from(theirs)), folders, OwnFiles).unwrap();
        let kernel = Self {
            device,
            _folder: folder,
        };
        let begun = kernel
            .ask(APP, INIT, 0, &words(&[7, 45, 4096, u32::MAX]))
            .unwrap();
        assert_eq!(begun[..4], 7_u32.to_le_bytes());
        kernel
    }

    fn real(&self, path: &str) -> std::path::PathBuf {
        self._folder.path().join(path)
    }

    fn ask(&self, user: u32, operation: u32, node: u64, body: &[u8]) -> Result<Vec<u8>, i32> {
        let mut message = words(&[40 + body.len() as u32, operation, 9, 0]);
        message.extend(node.to_le_bytes());
        message.extend(words(&[user, user, 1, 0]));
        message.extend(body);
        self.device.send(&message).unwrap();
        let mut answer = vec![0; 1 << 16];
        let len = self.device.recv(&mut answer).unwrap();
        answer.truncate(len);
        match i32::from_le_bytes(answer[4..8].try_into().unwrap()) {
            0 => Ok(answer.split_off(16)),
            error => Err(-error),
        }
    }

    fn look_up(&self, user: u32, folder: u64, name: &str) -> Result<u64, i32> {
        let entry = self.ask(user, LOOKUP, folder, format!("{name}\0").as_bytes())?;
        Ok(long(&entry, 0))
    }

    fn write(&self, user: u32, folder: u64, name: &str, text: &str) -> Result<u64, i32> {
        let mut body = words(&[libc_flags(), 0o644, 0, 0]);
        body.extend(format!("{name}\0").as_bytes());
        let created = self.ask(user, CREATE, folder, &body)?;
        let mut body = created[128..136].to_vec();
        body.extend(0_u64.to_le_bytes());
        body.extend(words(&[text.len() as u32, 0, 0, 0, 0, 0]));
        body.extend(text.as_bytes());
        self.ask(user, WRITE, long(&created, 0), &body)?;
        Ok(long(&created, 0))
    }

    fn read(&self, user: u32, file: u64) -> Result<String, i32> {
        let opened = self.ask(user, OPEN, file, &words(&[0, 0]))?;
        let mut body = opened[..8].to_vec();
        body.extend(0_u64.to_le_bytes());
        body.extend(words(&[4096, 0, 0, 0, 0, 0]));
        let content = self.ask(user, READ, file, &body)?;
        Ok(String::from_utf8(content).unwrap())
    }

    fn list(&self, user: u32, folder: u64) -> Vec<String> {
        let opened = self.ask(user, OPENDIR, folder, &words(&[0, 0])).unwrap();
        let mut names = Vec::new();
        let mut offset = 0_u64;
        loop {
            let mut body = opened[..8].to_vec();
            body.extend(offset.to_le_bytes());
            body.extend(words(&[64, 0, 0, 0, 0, 0]));
            let listed = self.ask(user, READDIR, folder, &body).unwrap();
            if listed.is_empty() {
                return names;
            }
            let mut rest = &listed[..];
            while !rest.is_empty() {
                offset = long(rest, 8);
                let len = u32::from_le_bytes(rest[16..20].try_into().unwrap()) as usize;
                names.push(String::from_utf8(rest[24..24 + len].to_vec()).unwrap());
                rest = &rest[(24 + len).next_multiple_of(8)..];
            }
        }
    }
}

fn libc_flags() -> u32 {
    1
}

const NOT_THERE: i32 = 2;
const DENIED: i32 = 13;
const BUSY: i32 = 16;

#[test]
fn files_lie_in_the_folders_of_the_person() -> io::Result<()> {
    let kernel = Kernel::start();
    let music = kernel.look_up(APP, ROOT, "Music").unwrap();
    let song = kernel.write(APP, music, "song.ogg", "la la").unwrap();
    assert_eq!(fs::read_to_string(kernel.real("music/song.ogg"))?, "la la");
    assert_eq!(kernel.read(APP, song).unwrap(), "la la");
    assert_eq!(kernel.list(APP, ROOT), ["Music"]);
    fs::write(kernel.real("base/note"), "hello")?;
    assert_eq!(kernel.look_up(APP, ROOT, "note"), Err(NOT_THERE));
    Ok(())
}

#[test]
fn rules_decide_about_the_files_of_others() {
    let kernel = Kernel::start();
    let own = kernel.write(APP, ROOT, "own", "mine").unwrap();
    assert_eq!(kernel.read(OTHER, own), Err(DENIED));
    assert_eq!(kernel.look_up(OTHER, ROOT, "own"), Err(NOT_THERE));
    assert_eq!(kernel.ask(OTHER, UNLINK, ROOT, b"own\0"), Err(DENIED));
    assert_eq!(kernel.list(OTHER, ROOT), ["Music"]);
    kernel.ask(APP, UNLINK, ROOT, b"own\0").unwrap();
    assert!(!kernel.real("base/own").exists());
}

#[test]
fn folders_are_seen_once() -> io::Result<()> {
    let kernel = Kernel::start();
    fs::create_dir_all(kernel.real("music/live"))?;
    fs::create_dir(kernel.real("music/old"))?;
    fs::create_dir(kernel.real("elsewhere"))?;
    symlink(kernel.real("music"), kernel.real("music/live/again"))?;
    symlink(kernel.real("music/old"), kernel.real("music/live/older"))?;
    symlink(kernel.real("elsewhere"), kernel.real("music/live/more"))?;
    symlink(kernel.real("elsewhere"), kernel.real("elsewhere/loop"))?;
    let music = kernel.look_up(APP, ROOT, "Music").unwrap();
    let live = kernel.look_up(APP, music, "live").unwrap();
    assert_eq!(kernel.list(APP, live), ["more"]);
    assert_eq!(kernel.look_up(APP, live, "again"), Err(NOT_THERE));
    let more = kernel.look_up(APP, live, "more").unwrap();
    assert!(kernel.list(APP, more).is_empty());
    Ok(())
}

#[test]
fn names_are_the_same_in_either_case() {
    let kernel = Kernel::start();
    let song = kernel.write(APP, ROOT, "Song.OGG", "la").unwrap();
    assert_eq!(kernel.look_up(APP, ROOT, "song.ogg"), Ok(song));
}

#[test]
fn renamed_files_keep_their_numbers_and_fixed_folders_their_place() {
    let kernel = Kernel::start();
    let mut body = words(&[0o755, 0]);
    body.extend(b"sub\0");
    kernel.ask(APP, MKDIR, ROOT, &body).unwrap();
    let sub = kernel.look_up(APP, ROOT, "sub").unwrap();
    let file = kernel.write(APP, ROOT, "a", "text").unwrap();
    let mut body = sub.to_le_bytes().to_vec();
    body.extend(b"a\0b\0");
    kernel.ask(APP, RENAME, ROOT, &body).unwrap();
    assert!(Path::new(&kernel.real("base/sub/b")).exists());
    assert_eq!(kernel.read(APP, file).unwrap(), "text");

    let mut body = sub.to_le_bytes().to_vec();
    body.extend(b"Music\0Music\0");
    assert_eq!(kernel.ask(APP, RENAME, ROOT, &body), Err(BUSY));
}
