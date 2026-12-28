use std::sync::{Arc, Weak};

use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_interfaces::android::content::{IClipboard, IOnPrimaryClipChangedListenerProxy};
use rikka_android_types::{ClipData, ClipDescription, ClipItem};
use rikka_clipboard::{Selection, TEXT_TYPES};

use crate::System;
use crate::uri_grants::READ;

const PLAIN_TEXT: &str = "text/plain";

/// What was copied last by an app, and who wants to know of such.
#[derive(Debug, Default)]
pub(crate) struct Copied {
    /// What an app copied, as long as nothing else of the desktop took its
    /// place.
    own: Option<ClipData>,
    by: u32,
    listeners: Vec<(i32, Binder)>,
}

impl Copied {
    pub(crate) fn forget_process(&mut self, process: i32) {
        self.listeners.retain(|(of, _)| *of != process);
    }
}

fn text_of(clip: &ClipData) -> Option<String> {
    let texts = clip.items.iter().filter_map(|item| {
        let uri = || item.uri.as_ref().map(|uri| uri.0.clone());
        item.text.clone().or_else(uri)
    });
    let texts: Vec<_> = texts.collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

pub(crate) struct ClipboardService(pub(crate) Arc<System>);

impl ClipboardService {
    /// Only the app the person uses may look at what was copied.
    fn may_read(&self, caller: Caller) -> bool {
        let state = self.0.state.lock();
        let focused = state.focused_window.as_ref();
        let window = state
            .windows
            .iter()
            .find(|window| Some(&window.client.0) == focused);
        let user = |process| state.processes.get(process).map(|process| process.user);
        window.is_some_and(|window| user(window.process) == Some(caller.user))
    }

    fn has_text(&self) -> bool {
        let types = self
            .0
            .clipboard
            .mime_types(Selection::Clipboard)
            .unwrap_or_default();
        types.iter().any(|kind| TEXT_TYPES.contains(&kind.as_str()))
    }

    fn clip(&self) -> Option<ClipData> {
        if let Some(own) = self.0.copied.lock().own.clone() {
            return Some(own);
        }
        let text = self.0.clipboard.text(Selection::Clipboard);
        let text = text
            .inspect_err(|error| tracing::debug!(%error, "desktop has no text to paste"))
            .ok()?;
        Some(ClipData {
            description: ClipDescription {
                types: vec![Some(PLAIN_TEXT.to_owned())],
                ..ClipDescription::default()
            },
            items: vec![ClipItem {
                text: Some(text),
                ..ClipItem::default()
            }],
            ..ClipData::default()
        })
    }
}

impl IClipboard for ClipboardService {
    fn set_primary_clip(
        &self,
        caller: Caller,
        clip: Option<ClipData>,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<()> {
        let Some(clip) = clip else {
            return Ok(());
        };
        let text = text_of(&clip);
        {
            let mut copied = self.0.copied.lock();
            copied.own = Some(clip);
            copied.by = caller.user;
        }
        if let Err(error) = self.0.clipboard.set_text(text.unwrap_or_default()) {
            tracing::error!(%error, "failed to copy to the desktop");
        }
        Ok(())
    }

    fn clear_primary_clip(
        &self,
        _: Caller,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<()> {
        self.0.copied.lock().own = None;
        if let Err(error) = self.0.clipboard.clear(Selection::Clipboard) {
            tracing::error!(%error, "failed to clear the desktop's clipboard");
        }
        Ok(())
    }

    fn get_primary_clip(
        &self,
        caller: Caller,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<Option<ClipData>> {
        let clip = self.may_read(caller).then(|| self.clip()).flatten();
        let from = self.0.copied.lock().by;
        for address in clip.iter().flat_map(|clip| &clip.items).filter_map(|item| item.uri.as_ref()) {
            self.0.let_open(from, caller.user, address, READ);
        }
        Ok(clip)
    }

    fn get_primary_clip_description(
        &self,
        caller: Caller,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<Option<ClipDescription>> {
        let clip = self.may_read(caller).then(|| self.clip()).flatten();
        Ok(clip.map(|clip| clip.description))
    }

    fn has_primary_clip(
        &self,
        caller: Caller,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<bool> {
        let has_own = self.0.copied.lock().own.is_some();
        Ok(self.may_read(caller) && (has_own || self.has_text()))
    }

    fn has_clipboard_text(
        &self,
        caller: Caller,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<bool> {
        Ok(self.may_read(caller) && self.has_text())
    }

    fn add_primary_clip_changed_listener(
        &self,
        caller: Caller,
        listener: Option<Binder>,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<()> {
        if let Some(listener) = listener {
            self.0
                .copied
                .lock()
                .listeners
                .push((caller.process, listener));
        }
        Ok(())
    }

    fn remove_primary_clip_changed_listener(
        &self,
        _: Caller,
        listener: Option<Binder>,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: i32,
    ) -> Result<()> {
        self.0
            .copied
            .lock()
            .listeners
            .retain(|(_, known)| Some(known) != listener.as_ref());
        Ok(())
    }
}

impl System {
    /// Tells apps from now on when something is copied anywhere.
    pub(crate) fn watch_clipboard(self: &Arc<Self>) -> crate::Result<()> {
        let system = Arc::downgrade(self);
        self.clipboard.watch(move |change| {
            if let Some(system) = Weak::upgrade(&system)
                && change.selection() == Selection::Clipboard
            {
                system.clipboard_changed(change.is_ours());
            }
        })?;
        Ok(())
    }

    fn clipboard_changed(&self, is_ours: bool) {
        let listeners: Vec<_> = {
            let mut copied = self.copied.lock();
            if !is_ours {
                copied.own = None;
            }
            copied
                .listeners
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect()
        };
        for listener in listeners {
            let told = IOnPrimaryClipChangedListenerProxy(listener).dispatch_primary_clip_changed();
            if let Err(error) = told {
                tracing::debug!(%error, "app hears no more of the clipboard");
            }
        }
    }
}
