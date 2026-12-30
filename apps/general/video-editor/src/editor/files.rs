use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rikka_app::prelude::*;
use rikka_dialog::{Chooser, ChooserResponse, Filter};
use rikka_video_project::{Document, EXTENSION, MediaId, Project};

use super::VideoEditor;
use super::session::Session;
use super::writing::Draft;

#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingAction {
    Close,
    StartOver,
    Open(Option<PathBuf>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnsavedPrompt {
    action: PendingAction,
    saving: bool,
}

impl UnsavedPrompt {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }
}

#[derive(Debug, Default)]
pub(crate) struct Writing {
    opened: u64,
    running: bool,
    next: Option<PathBuf>,
}

fn projects() -> Filter {
    Filter::named(tr!("video-editor.file.projects").to_string()).pattern(format!("*.{EXTENSION}"))
}

pub(crate) fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
}

impl VideoEditor {
    pub(crate) fn name(&self) -> String {
        match self.document.path().and_then(Path::file_stem) {
            Some(stem) => stem.to_string_lossy().into_owned(),
            None => tr!("video-editor.untitled").to_string(),
        }
    }

    pub(crate) fn is_modified(&self) -> bool {
        self.document.is_modified() || self.session.writing.as_ref().is_some_and(Draft::is_dirty)
    }

    pub(crate) fn unsaved_prompt(&self) -> Option<&UnsavedPrompt> {
        self.unsaved_prompt.as_ref()
    }

    pub(crate) fn is_asking(&self) -> bool {
        self.unsaved_prompt.is_some()
    }

    fn confirm_unsaved(&mut self, action: PendingAction) {
        if self.unsaved_prompt.is_some() {
            return;
        }
        match self.is_modified() {
            true => {
                self.pause();
                self.unsaved_prompt = Some(UnsavedPrompt {
                    action,
                    saving: false,
                });
            }
            false => self.perform(action),
        }
    }

    pub(crate) fn ask_to_close(&mut self) {
        self.close_export_sheet();
        match self.is_exporting() {
            true => self.leaving_export = true,
            false => self.confirm_unsaved(PendingAction::Close),
        }
    }

    pub(crate) fn leave_export(&mut self, leaves: bool) {
        self.leaving_export = false;
        if leaves {
            self.cancel_export();
            self.confirm_unsaved(PendingAction::Close);
        }
    }

    pub(crate) fn ask_to_start_over(&mut self) {
        self.confirm_unsaved(PendingAction::StartOver);
    }

    pub(crate) fn ask_to_open(&mut self) {
        self.confirm_unsaved(PendingAction::Open(None));
    }

    pub(crate) fn ask_to_open_project(&mut self, path: PathBuf) {
        self.confirm_unsaved(PendingAction::Open(Some(path)));
    }
    pub(crate) fn answer(&mut self, answer: Unsaved) {
        let Some(unsaved_prompt) = self.unsaved_prompt.clone() else {
            return;
        };
        match answer {
            Unsaved::Cancel => self.unsaved_prompt = None,
            Unsaved::Discard => {
                self.unsaved_prompt = None;
                self.perform(unsaved_prompt.action);
            }
            Unsaved::Save => {
                self.unsaved_prompt = Some(UnsavedPrompt {
                    saving: true,
                    ..unsaved_prompt
                });
                self.save();
            }
        }
    }

    fn perform(&mut self, action: PendingAction) {
        match action {
            PendingAction::Close => request_window(WindowRequest::Close),
            PendingAction::StartOver => self.hold(Document::new()),
            PendingAction::Open(Some(path)) => self.open_project(path),
            PendingAction::Open(None) => self.select_project(),
        }
    }

    fn saved_then(&mut self, saved: bool) {
        let Some(unsaved_prompt) = self.unsaved_prompt.take_if(|prompt| prompt.saving) else {
            return;
        };
        if saved {
            self.confirm_unsaved(unsaved_prompt.action);
        }
    }

    pub(crate) fn save(&mut self) {
        match self.document.path() {
            Some(path) => {
                let path = path.to_path_buf();
                self.write(path);
            }
            None => self.save_as(),
        }
    }

    pub(crate) fn save_as(&mut self) {
        let named = format!("{}.{EXTENSION}", self.name());
        let chooser = Chooser::save(tr!("video-editor.save.title").to_string())
            .parent(window_identifier())
            .accept_label(tr!("video-editor.save.accept").to_string())
            .current_name(named)
            .filter(projects());
        let chooser = match self
            .document
            .path()
            .and_then(Path::parent)
            .or(self.folder.as_deref())
        {
            Some(folder) => chooser.current_folder(folder),
            None => chooser,
        };
        let opened = self.writing.opened;
        spawn_blocking(
            move || chooser.run(),
            move |editor: &mut VideoEditor, selected: rikka_dialog::Result<ChooserResponse>| {
                if editor.writing.opened != opened {
                    skip_view();
                    return;
                }
                match selected {
                    Ok(ChooserResponse::Files(paths)) => match paths.into_iter().next() {
                        Some(path) => {
                            editor.write(rikka_fs::with_extension(&path, EXTENSION));
                        }
                        None => editor.saved_then(false),
                    },
                    Ok(ChooserResponse::Cancelled) => editor.saved_then(false),
                    Err(trouble) => {
                        editor.notice = Some(tr!(
                            "video-editor.save.unasked",
                            reason = &trouble.to_string()
                        ));
                        editor.saved_then(false);
                    }
                }
            },
        );
    }

    pub(super) fn write(&mut self, path: PathBuf) {
        self.commit_marker();
        self.commit_text();
        if self.writing.running {
            self.writing.next = Some(path);
            return;
        }
        self.writing.running = true;
        let opened = self.writing.opened;
        let project = Arc::clone(self.project());
        let revision = self.document.revision();
        let target = path.clone();
        spawn_blocking(
            move || rikka_video_project::save(&project, &target),
            move |editor: &mut VideoEditor, result: rikka_video_project::Result<()>| {
                editor.written(opened, &path, revision, result);
            },
        );
    }

    fn written(
        &mut self,
        opened: u64,
        path: &Path,
        revision: u64,
        result: rikka_video_project::Result<()>,
    ) {
        self.writing.running = false;
        let next = self.writing.next.take();
        let saved = result.is_ok();
        if let Err(error) = result {
            self.notice = Some(tr!("video-editor.save.failed", reason = &error.to_string()));
        } else if self.writing.opened == opened {
            self.folder = path.parent().map(Path::to_path_buf);
            self.document.saved(path.to_path_buf(), revision);
        }
        if let Some(next) = next {
            self.write(next);
        } else if self.writing.opened == opened {
            self.saved_then(saved);
        }
    }

    fn select_project(&mut self) {
        let chooser = Chooser::open(tr!("video-editor.open.title").to_string())
            .parent(window_identifier())
            .accept_label(tr!("video-editor.open.accept").to_string())
            .filter(projects());
        let chooser = match &self.folder {
            Some(folder) => chooser.current_folder(folder),
            None => chooser,
        };
        spawn_blocking(
            move || chooser.run(),
            |editor: &mut VideoEditor, selected: rikka_dialog::Result<ChooserResponse>| {
                match selected {
                    Ok(ChooserResponse::Files(paths)) => match paths.into_iter().next() {
                        Some(path) => editor.open_project(path),
                        None => skip_view(),
                    },
                    Ok(ChooserResponse::Cancelled) => skip_view(),
                    Err(trouble) => {
                        editor.notice = Some(tr!(
                            "video-editor.open.unasked",
                            reason = &trouble.to_string()
                        ));
                    }
                }
            },
        );
    }

    pub(super) fn open_project(&mut self, path: PathBuf) {
        spawn_blocking(
            move || Document::open(path),
            |editor: &mut VideoEditor, result: rikka_video_project::Result<Document>| match result {
                Ok(document) => {
                    editor.folder = document
                        .path()
                        .and_then(Path::parent)
                        .map(Path::to_path_buf);
                    editor.hold(document);
                    editor.scale.fit(editor.project().end());
                }
                Err(error) => {
                    editor.notice =
                        Some(tr!("video-editor.open.failed", reason = &error.to_string()));
                }
            },
        );
    }

    pub(super) fn opened(&self) -> u64 {
        self.writing.opened
    }

    pub(super) fn hold(&mut self, document: Document) {
        self.end_transition_preview();
        self.pause();
        self.session = Session::default();
        self.sheet = None;
        self.live.settle();
        for path in linked(self.project()).values() {
            self.media_previews.forget(path);
        }
        self.document = document;
        self.writing.opened += 1;
        self.writing.next = None;
        self.offline = Arc::default();
        self.linked = None;
        self.asking_relink = true;
        self.notice = None;
        self.transport.seek(0);
        self.changed();
    }

    pub(crate) fn look_for_missing(&mut self) {
        let linked = linked(self.project());
        if self.linked.as_ref() == Some(&linked) {
            return;
        }
        self.linked = Some(linked.clone());
        spawn_blocking(
            move || {
                let missing = missing(&linked);
                (linked, missing)
            },
            |editor: &mut VideoEditor, (linked, missing): (Linked, BTreeSet<MediaId>)| {
                if editor.linked.as_ref() != Some(&linked) {
                    skip_view();
                    return;
                }
                let asking = std::mem::take(&mut editor.asking_relink);
                let mut returned = false;
                for path in editor
                    .offline
                    .iter()
                    .filter(|media| !missing.contains(media))
                    .filter_map(|media| linked.get(media))
                {
                    editor.media_previews.forget(path);
                    returned = true;
                }
                let changed = missing != *editor.offline;
                if changed {
                    editor.offline = Arc::new(missing);
                    editor.watch_offline(&linked);
                }
                if returned {
                    editor.playback.reread_media();
                }
                match asking && !editor.offline.is_empty() {
                    true => editor.open_relink(),
                    false if !changed => skip_view(),
                    false => {}
                }
            },
        );
    }

    fn watch_offline(&mut self, linked: &Linked) {
        self.offline_watch = None;
        let paths: Vec<PathBuf> = self
            .offline
            .iter()
            .filter_map(|media| linked.get(media).cloned())
            .collect();
        if paths.is_empty() {
            return;
        }
        let sender = self.sender.clone();
        let watch = rikka_xdg::Watch::paths(paths, move || {
            let _ = sender.send(VideoEditor::recheck_media);
        });
        match watch {
            Ok(watch) => self.offline_watch = Some(watch),
            Err(error) => tracing::warn!(%error, "cannot watch offline media"),
        }
    }

    fn recheck_media(&mut self) {
        self.linked = None;
        self.look_for_missing();
        skip_view();
    }
}

pub(crate) type Linked = BTreeMap<MediaId, PathBuf>;

fn linked(project: &Project) -> Linked {
    let used: BTreeSet<MediaId> = project
        .clips()
        .filter_map(|(_, clip)| clip.media())
        .collect();
    used.into_iter()
        .filter_map(|media| Some((media, project.media(media)?.path().to_path_buf())))
        .collect()
}

fn missing(linked: &Linked) -> BTreeSet<MediaId> {
    linked
        .iter()
        .filter(|(_, path)| !path.is_file())
        .map(|(media, _)| *media)
        .collect()
}
