use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use rikka_android_binder::Caller;
use rikka_android_content::Remote;
use rikka_android_session::{Choice, Purpose, Question};
use rikka_android_types::{
    ActivityInfo, ClipData, ClipDescription, ClipItem, ComponentName, Intent, Uri,
};

use crate::activities::ResultTo;
use crate::activity_task_manager::Beginning;
use crate::packages::ANY_USER_GRANT;
use crate::uri_grants::{PERSISTABLE, PREFIX, READ, WRITE};
use crate::{Error, Pick, System, Wish};

const THREAD: &str = "rikka-android-picker";
const RESULT_OK: i32 = -1;
const RESULT_CANCELED: i32 = 0;
const SEND: &str = "android.intent.action.SEND";
const SEND_SEVERAL: &str = "android.intent.action.SEND_MULTIPLE";
const VIEW: &str = "android.intent.action.VIEW";
const CHOOSER: &str = "android.intent.action.CHOOSER";
const TEXT: &str = "android.intent.extra.TEXT";
const TARGET: &str = "android.intent.extra.INTENT";
const TITLE: &str = "android.intent.extra.TITLE";
const TYPES: &str = "android.intent.extra.MIME_TYPES";
const SEVERAL: &str = "android.intent.extra.ALLOW_MULTIPLE";
const MOST_IMAGES: &str = "android.provider.extra.PICK_IMAGES_MAX";
const NAME: &str = "_display_name";
const CONTENT: &str = "content";
const FILE: &str = "file";

pub(crate) struct Finding {
    wish: Wish,
    flags: i32,
}

pub(crate) fn finding(intent: &Intent) -> Option<Finding> {
    let extras = intent.extras.as_ref();
    let types = extras.and_then(|extras| extras.texts(TYPES));
    let types = types.unwrap_or_else(|| Vec::from_iter(intent.mime_type.clone()));
    let is_several = extras.and_then(|extras| extras.bool(SEVERAL)) == Some(true);
    let lasting = READ | WRITE | PERSISTABLE;
    let files = |types, is_several| Wish::Files { types, is_several };
    let (wish, flags) = match intent.action.as_deref()? {
        "android.intent.action.OPEN_DOCUMENT" => (files(types, is_several), lasting),
        "android.intent.action.GET_CONTENT" => (files(types, is_several), READ),
        "android.intent.action.OPEN_DOCUMENT_TREE" => (Wish::Folder, lasting | PREFIX),
        "android.intent.action.CREATE_DOCUMENT" => {
            let name = extras.and_then(|extras| extras.text(TITLE));
            let name = name.unwrap_or_default();
            (Wish::NewFile { name }, lasting)
        }
        "android.provider.action.PICK_IMAGES" => {
            let most = extras.and_then(|extras| extras.int(MOST_IMAGES));
            let types = match types.is_empty() {
                true => ["image/*", "video/*"].map(str::to_owned).to_vec(),
                false => types,
            };
            (files(types, most.is_some_and(|most| most > 1)), READ)
        }
        "android.intent.action.PICK" => {
            let kind = match intent.mime_type.as_deref() {
                Some("vnd.android.cursor.dir/image") => "image/*",
                Some("vnd.android.cursor.dir/video") => "video/*",
                Some("vnd.android.cursor.dir/audio") => "audio/*",
                Some(kind) if kind.starts_with("image/") || kind.starts_with("video/") => kind,
                _ => return None,
            };
            (files(vec![kind.to_owned()], is_several), READ)
        }
        _ => return None,
    };
    let is_open = intent.component.is_none() && intent.package.is_none();
    is_open.then_some(Finding { wish, flags })
}

pub(crate) fn chooser_target(intent: &Intent) -> Option<Intent> {
    let is_chooser = intent.action.as_deref() == Some(CHOOSER) && intent.component.is_none();
    let mut target: Intent = intent
        .extras
        .as_ref()
        .filter(|_| is_chooser)?
        .parcelable(TARGET)?;
    let modes = READ | WRITE | PREFIX | PERSISTABLE;
    target.flags |= intent.flags & modes;
    target.clip = target.clip.or_else(|| intent.clip.clone());
    Some(target)
}

fn files_of(intent: &Intent) -> Vec<Uri> {
    let items = intent.clip.iter().flat_map(|clip| &clip.items);
    let handed = items.filter_map(|item| item.uri.clone());
    handed.collect()
}

fn text_of(intent: &Intent) -> Option<String> {
    intent.extras.as_ref()?.text(TEXT)
}

fn is_sending(intent: &Intent) -> bool {
    matches!(intent.action.as_deref(), Some(SEND | SEND_SEVERAL))
}

fn is_viewing_file(intent: &Intent) -> bool {
    let scheme = intent.data.as_ref().and_then(Uri::scheme);
    intent.action.as_deref() == Some(VIEW) && matches!(scheme, Some(CONTENT | FILE))
}

pub(crate) fn desktop_choices(intent: &Intent) -> Vec<Choice> {
    let mut choices = Vec::new();
    if is_viewing_file(intent) {
        choices.push(Choice::Desktop);
    }
    if is_sending(intent) && text_of(intent).is_some() {
        choices.push(Choice::Copy);
    }
    if is_sending(intent) && !files_of(intent).is_empty() {
        choices.push(Choice::Save);
    }
    choices
}

impl System {
    pub(crate) fn in_background(self: &Arc<Self>, work: impl FnOnce(&Arc<Self>) + Send + 'static) {
        let system = Arc::clone(self);
        let begun = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || work(&system));
        if let Err(error) = begun {
            tracing::error!(%error, "failed to ask the person");
        }
    }

    fn caller_label(&self, caller: Option<Caller>) -> String {
        let package = caller.and_then(|caller| self.package_of(caller.user));
        let label = package
            .as_deref()
            .and_then(|package| self.label_of(package));
        label.or(package).unwrap_or_default()
    }

    pub(crate) fn find_for(
        self: &Arc<Self>,
        finding: Finding,
        caller: Caller,
        to: Option<ResultTo>,
    ) {
        self.in_background(move |system| {
            let is_folder = matches!(finding.wish, Wish::Folder);
            let is_new = matches!(finding.wish, Wish::NewFile { .. });
            let mut paths = system.desk.pick(&Pick {
                title: system.caller_label(Some(caller)),
                over: system.handle_of(caller.user),
                wish: finding.wish,
            });
            let Some(to) = to else {
                return;
            };
            if is_new {
                paths.retain(|path| {
                    make_file(path)
                        .inspect_err(|error| tracing::error!(%error, "failed to make a file"))
                        .is_ok()
                });
            }
            let documents = &system.documents;
            let found: Vec<_> = paths
                .iter()
                .map(|path| match is_folder {
                    true => documents.tree_address_of(path),
                    false => documents.address_of(path),
                })
                .collect();
            if found.is_empty() {
                return system.give_result(to, RESULT_CANCELED, None);
            }
            for address in &found {
                system.let_open(ANY_USER_GRANT, caller.user, address, finding.flags);
            }
            let types = paths.iter().map(|path| documents.type_of(path));
            let mut data = Intent {
                clip: Some(clip_of(&found, types.collect())),
                flags: finding.flags,
                ..Intent::blank()
            };
            if let [address] = found.as_slice() {
                data.data = Some(address.clone());
            }
            system.give_result(to, RESULT_OK, Some(data));
        });
    }

    pub(crate) fn choose_for(self: &Arc<Self>, beginning: Beginning, found: Vec<ActivityInfo>) {
        self.in_background(move |system| system.choose(beginning, found));
    }

    fn choose(self: &Arc<Self>, mut beginning: Beginning, mut found: Vec<ActivityInfo>) {
        if beginning.mime_type.is_none() && beginning.intent.mime_type.is_none() {
            let address = beginning.intent.data.clone();
            beginning.mime_type = address.and_then(|address| self.type_at(&address));
        }
        if found.is_empty() {
            let mime_type = beginning
                .mime_type
                .clone()
                .or(beginning.intent.mime_type.clone());
            found = self.activities_for(&beginning.intent, mime_type.as_deref());
        }
        let own = beginning.caller.map(|caller| caller.user as i32);
        found.retain(|info| {
            let component = &info.component;
            component.is_exported || Some(component.application.uid) == own
        });
        let extra = desktop_choices(&beginning.intent);
        let apps = found.iter().map(|info| self.choice_of(info));
        let choices: Vec<_> = apps.chain(extra).collect();
        let over = beginning
            .caller
            .and_then(|caller| self.handle_of(caller.user));
        let picked = match choices.len() {
            0 => None,
            1 => Some(0),
            _ => {
                let question = Question::Choice {
                    purpose: match is_sending(&beginning.intent) {
                        true => Purpose::Share,
                        false => Purpose::Open,
                    },
                    choices: choices.clone(),
                };
                self.desk.ask(&question, over.as_deref()).first().copied()
            }
        };
        let outcome = match (picked, picked.and_then(|picked| choices.get(picked))) {
            (Some(picked), Some(Choice::App { .. })) => {
                let item = &found[picked].component.item;
                beginning.intent.component = Some(ComponentName {
                    package: item.package_name.clone().unwrap_or_default(),
                    class: item.name.clone().unwrap_or_default(),
                });
                self.start_activity(beginning).map(|_| None)
            }
            (_, Some(choice)) => {
                let done = self.do_for_desktop(choice, &beginning);
                done.map(|()| beginning.result_to).map_err(Error::Store)
            }
            _ => Ok(beginning.result_to),
        };
        match outcome {
            Ok(Some(to)) if to.request >= 0 => self.give_result(to, RESULT_CANCELED, None),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "failed to do what the person chose"),
        }
    }

    fn choice_of(&self, info: &ActivityInfo) -> Choice {
        let item = &info.component.item;
        let package = item.package_name.clone().unwrap_or_default();
        let device = self.device.lock().clone();
        let packages = self.packages.lock();
        let app = packages.get(&package);
        let own = app.and_then(|app| app.text(item.label, &device));
        let label = own.or_else(|| app.and_then(|app| app.label(&device)));
        drop(packages);
        Choice::App {
            label: label.unwrap_or_else(|| package.clone()),
            icon: self.icon_file(&package),
        }
    }

    fn do_for_desktop(self: &Arc<Self>, choice: &Choice, beginning: &Beginning) -> io::Result<()> {
        let intent = &beginning.intent;
        match choice {
            Choice::Copy => {
                let text = text_of(intent).unwrap_or_default();
                self.clipboard.set_text(text).map_err(io::Error::other)
            }
            Choice::Desktop => match &intent.data {
                Some(address) => self.desk.open_file(&self.file_at(address)?),
                None => Ok(()),
            },
            Choice::Save => {
                for address in files_of(intent) {
                    let name = self.name_at(&address);
                    let paths = self.desk.pick(&Pick {
                        title: self.caller_label(beginning.caller),
                        over: beginning
                            .caller
                            .and_then(|caller| self.handle_of(caller.user)),
                        wish: Wish::NewFile { name },
                    });
                    if let Some(path) = paths.first() {
                        self.copy_from(&address, path)?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn remote(self: &Arc<Self>, address: &Uri) -> Option<Remote> {
        let caller = Caller {
            process: Self::PROCESS,
            user: ANY_USER_GRANT,
        };
        let holder = self.provider_holder(caller, address.authority()?);
        let holder = holder
            .inspect_err(|error| tracing::warn!(%error, address = address.0, "nobody offers this"))
            .ok()??;
        holder.provider.map(Remote)
    }

    fn type_at(self: &Arc<Self>, address: &Uri) -> Option<String> {
        if address.scheme() != Some(CONTENT) {
            return None;
        }
        self.remote(address)?.kind(address).ok()?
    }

    fn name_at(self: &Arc<Self>, address: &Uri) -> String {
        let table = self
            .remote(address)
            .and_then(|remote| remote.query(address, &[NAME]).ok()?);
        let name = table.and_then(|table| table.text(0, NAME).map(str::to_owned));
        let name = name.unwrap_or_else(|| address.path().unwrap_or_default().to_owned());
        name.rsplit('/').next().unwrap_or_default().to_owned()
    }

    pub(crate) fn copy_from(self: &Arc<Self>, address: &Uri, to: &Path) -> io::Result<()> {
        if let Some(own) = self.own_path(address) {
            std::fs::copy(own, to)?;
            return Ok(());
        }
        let remote = self.remote(address);
        let file = remote.map(|remote| remote.open(address, "r")).transpose();
        let file = file.map_err(io::Error::other)?.flatten();
        let file = file.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        io::copy(&mut File::from(file), &mut File::create(to)?)?;
        Ok(())
    }

    fn own_path(&self, address: &Uri) -> Option<PathBuf> {
        if address.scheme() != Some(FILE) {
            return self.documents.path_of(address);
        }
        let path = percent_encoding::percent_decode_str(address.path()?);
        self.shared_path(&path.decode_utf8().ok()?)
    }

    fn file_at(self: &Arc<Self>, address: &Uri) -> io::Result<PathBuf> {
        if let Some(own) = self.own_path(address) {
            return Ok(own);
        }
        let folder = tempfile::Builder::new()
            .prefix("rikka-android-")
            .tempdir()?
            .keep();
        let path = folder.join(match self.name_at(address) {
            name if name.is_empty() => CONTENT.to_owned(),
            name => name,
        });
        self.copy_from(address, &path)?;
        Ok(path)
    }

    /// Opens files of the person in an app.
    pub fn open_files(self: &Arc<Self>, package: &str, files: &[PathBuf]) -> crate::Result<()> {
        let app = self.installed(package)?;
        for file in files {
            let file = std::path::absolute(file)?;
            std::fs::metadata(&file)?;
            let address = self.documents.address_of(&file);
            let mime_type = self.documents.type_of(&file);
            let flags = READ | WRITE | PERSISTABLE;
            self.let_open(ANY_USER_GRANT, app.user(), &address, flags);
            let mut intent = Intent::new(VIEW);
            intent.package = Some(package.to_owned());
            intent.data = Some(address);
            intent.mime_type = Some(mime_type);
            intent.flags = flags;
            self.begin(intent)?;
        }
        Ok(())
    }
}

fn make_file(path: &Path) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    options.open(path).map(drop)
}

fn clip_of(addresses: &[Uri], types: Vec<String>) -> ClipData {
    let items = addresses.iter().map(|address| ClipItem {
        uri: Some(address.clone()),
        ..ClipItem::default()
    });
    ClipData {
        description: ClipDescription::of_types(types),
        items: items.collect(),
        ..ClipData::default()
    }
}
