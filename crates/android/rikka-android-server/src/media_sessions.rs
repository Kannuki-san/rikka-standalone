use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use futures_util::StreamExt as _;
use rikka_android_binder::{Binder, Call, Caller, Error, Object, Result, Writer};
use rikka_android_interfaces::android::media::session::{
    ISession, ISessionCallbackProxy, ISessionController, ISessionControllerCallbackProxy,
    ISessionControllerServer, ISessionManager, ISessionServer,
};
use rikka_android_types::{
    AudioAttributes, Bundle, IntentTarget, MediaMetadata, PlaybackInfo, PlaybackState, Rating, Uri,
    Variant,
};
use rikka_mpris::{Abilities, Command, Playback, Publisher, Status, Track};
use rikka_sync::Mutex;
use rikka_worker::block_on;
use rustix::time::{ClockId, clock_gettime};

use crate::System;

const THREAD: &str = "rikka-android-media";

const PLAYING: [i32; 3] = [3, 4, 5];
const PAUSED: i32 = 2;
const BUFFERING: i32 = 6;

const CAN_PAUSE: i64 = 1 << 1;
const CAN_PLAY: i64 = 1 << 2;
const CAN_GO_BACK: i64 = 1 << 4;
const CAN_GO_ON: i64 = 1 << 5;
const CAN_SEEK: i64 = 1 << 8;
const CAN_TOGGLE: i64 = 1 << 9;

const TITLE: [&str; 2] = [
    "android.media.metadata.DISPLAY_TITLE",
    "android.media.metadata.TITLE",
];
const ARTIST: [&str; 2] = [
    "android.media.metadata.ARTIST",
    "android.media.metadata.DISPLAY_SUBTITLE",
];
const ALBUM: &str = "android.media.metadata.ALBUM";
const LENGTH: &str = "android.media.metadata.DURATION";
const PICTURES: [&str; 3] = [
    "android.media.metadata.ALBUM_ART_URI",
    "android.media.metadata.ART_URI",
    "android.media.metadata.DISPLAY_ICON_URI",
];

/// Something an app plays, that others may see and steer.
struct Session {
    system: Weak<System>,
    package: String,
    owner: Caller,
    tag: Option<String>,
    information: Bundle,
    callback: ISessionCallbackProxy,
    shown: Mutex<Shown>,
}

#[derive(Default)]
struct Shown {
    is_active: bool,
    flags: i32,
    metadata: Option<MediaMetadata>,
    state: Option<PlaybackState>,
    extras: Option<Bundle>,
    queue_title: Option<String>,
    rating_kind: i32,
    launcher: Option<IntentTarget>,
    attributes: Option<AudioAttributes>,
    listeners: Vec<ISessionControllerCallbackProxy>,
    publisher: Option<Publisher>,
}

fn elapsed() -> i64 {
    let time = clock_gettime(ClockId::Boottime);
    time.tv_sec * 1000 + time.tv_nsec / 1_000_000
}

fn position(state: &PlaybackState) -> Duration {
    let passed = match PLAYING.contains(&state.state) {
        true => (elapsed() - state.update_time) as f64 * f64::from(state.speed),
        false => 0.0,
    };
    Duration::from_millis((state.position as f64 + passed).max(0.0) as u64)
}

fn track(metadata: &MediaMetadata, package: &str) -> Option<Track> {
    let values = metadata.values.as_ref()?;
    let first = |names: &[&str]| names.iter().find_map(|name| values.text(name));
    let title = first(&TITLE)?;
    let length = match values.get(LENGTH) {
        Some(Variant::Long(length)) => u64::try_from(length).ok().map(Duration::from_millis),
        _ => None,
    };
    let art = first(&PICTURES).filter(|uri| uri.starts_with("http"));
    Some(Track {
        id: format!("{package}/{title}"),
        title,
        artists: first(&ARTIST).into_iter().collect(),
        album: values.text(ALBUM),
        length: length.filter(|length| !length.is_zero()),
        art: art.map(rikka_mpris::Art::Web),
        ..Track::default()
    })
}

impl Shown {
    fn playback(&self, package: &str) -> Option<Playback> {
        let state = self.state.as_ref().filter(|_| self.is_active)?;
        let status = match state.state {
            state if PLAYING.contains(&state) || state == BUFFERING => Status::Playing,
            PAUSED => Status::Paused,
            _ => return None,
        };
        let can = |action: i64| state.actions & action != 0;
        Some(Playback {
            status,
            track: self
                .metadata
                .as_ref()
                .and_then(|metadata| track(metadata, package)),
            position: position(state),
            rate: f64::from(state.speed).max(0.1),
            abilities: Abilities {
                play: can(CAN_PLAY | CAN_TOGGLE),
                pause: can(CAN_PAUSE | CAN_TOGGLE),
                next: can(CAN_GO_ON),
                previous: can(CAN_GO_BACK),
                seek: can(CAN_SEEK),
                control: true,
            },
            ..Playback::default()
        })
    }
}

impl Session {
    /// Lets all who steer the session know of a change.
    fn tell(&self, tell: impl Fn(&ISessionControllerCallbackProxy) -> Result<()>) {
        self.shown
            .lock()
            .listeners
            .retain(|listener| match tell(listener) {
                Ok(()) => true,
                Err(error) => {
                    tracing::debug!(%error, "nobody steers the session any more");
                    false
                }
            });
    }

    /// Shows the desktop what plays, as long as something does.
    fn show(self: &Arc<Self>) {
        let mut shown = self.shown.lock();
        let Some(playback) = shown.playback(&self.package) else {
            shown.publisher = None;
            return;
        };
        if shown.publisher.is_none() {
            shown.publisher = self.publish();
        }
        if let Some(publisher) = &shown.publisher {
            publisher.show(playback);
        }
    }

    fn publish(self: &Arc<Self>) -> Option<Publisher> {
        let name = self.package.replace('.', "_");
        let label = self
            .system
            .upgrade()
            .and_then(|system| system.label_of(&self.package));
        let served = Publisher::builder(name)
            .identity(label.unwrap_or_else(|| self.package.clone()))
            .desktop_entry(self.package.clone())
            .serve();
        let (publisher, mut commands) = match served {
            Ok(served) => served,
            Err(error) => {
                tracing::warn!(%error, "desktop does not see what plays");
                return None;
            }
        };
        let session = Arc::downgrade(self);
        let hears = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                while let Some(command) = block_on(commands.next()) {
                    let Some(session) = session.upgrade() else {
                        return;
                    };
                    if let Err(error) = session.obey(&command) {
                        tracing::debug!(%error, "app does not hear what the person wants");
                    }
                }
            });
        hears.ok().map(|_| publisher)
    }

    fn obey(&self, command: &Command) -> Result<()> {
        let own = Caller::own();
        let (package, process, user) = (Some("android".to_owned()), own.process, own.user as i32);
        let callback = &self.callback;
        match command {
            Command::Play => callback.on_play(&package, &process, &user),
            Command::Pause => callback.on_pause(&package, &process, &user),
            Command::PlayPause => {
                let state = self.shown.lock().state.as_ref().map(|state| state.state);
                match state.is_some_and(|state| PLAYING.contains(&state)) {
                    true => callback.on_pause(&package, &process, &user),
                    false => callback.on_play(&package, &process, &user),
                }
            }
            Command::Stop => callback.on_stop(&package, &process, &user),
            Command::Next => callback.on_next(&package, &process, &user),
            Command::Previous => callback.on_previous(&package, &process, &user),
            Command::SeekTo(to) => {
                callback.on_seek_to(&package, &process, &user, &(to.as_millis() as i64))
            }
            Command::SeekBy { forward, by } => {
                let now = self
                    .shown
                    .lock()
                    .state
                    .as_ref()
                    .map(position)
                    .unwrap_or_default();
                let to = if *forward {
                    now + *by
                } else {
                    now.saturating_sub(*by)
                };
                callback.on_seek_to(&package, &process, &user, &(to.as_millis() as i64))
            }
            _ => Ok(()),
        }
    }
}

struct Owner(Arc<Session>);

/// Takes a queue in pieces, which nobody here shows.
struct QueueTaker;

impl Object for QueueTaker {
    fn descriptor(&self) -> &str {
        ""
    }

    fn transact(&self, _: Call) -> Result<Writer> {
        let mut answer = Writer::new();
        answer.status(None);
        Ok(answer)
    }
}

impl ISession for Owner {
    fn get_controller(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(Binder::new(ISessionControllerServer(Controller(
            Arc::clone(&self.0),
        )))))
    }

    fn set_flags(&self, _: Caller, flags: i32) -> Result<()> {
        self.0.shown.lock().flags = flags;
        Ok(())
    }

    fn set_active(&self, _: Caller, is_active: bool) -> Result<()> {
        self.0.shown.lock().is_active = is_active;
        self.0.show();
        Ok(())
    }

    fn set_launch_pending_intent(&self, _: Caller, launcher: Option<IntentTarget>) -> Result<()> {
        self.0.shown.lock().launcher = launcher;
        Ok(())
    }

    fn destroy_session(&self, _: Caller) -> Result<()> {
        self.0.shown.lock().publisher = None;
        self.0
            .tell(ISessionControllerCallbackProxy::on_session_destroyed);
        Ok(())
    }

    fn set_metadata(
        &self,
        _: Caller,
        metadata: Option<MediaMetadata>,
        _: i64,
        _: Option<String>,
    ) -> Result<()> {
        self.0.shown.lock().metadata = metadata.clone();
        self.0
            .tell(|listener| listener.on_metadata_changed(&metadata));
        self.0.show();
        Ok(())
    }

    fn set_playback_state(&self, _: Caller, state: Option<PlaybackState>) -> Result<()> {
        self.0.shown.lock().state = state.clone();
        self.0
            .tell(|listener| listener.on_playback_state_changed(&state));
        self.0.show();
        Ok(())
    }

    fn get_binder_for_set_queue(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(Binder::new(QueueTaker)))
    }

    fn set_queue_title(
        &self,
        _: Caller,
        title: Option<rikka_android_binder::CharSequence>,
    ) -> Result<()> {
        self.0.shown.lock().queue_title = title.and_then(|title| title.0);
        Ok(())
    }

    fn set_extras(&self, _: Caller, extras: Option<Bundle>) -> Result<()> {
        self.0.shown.lock().extras = extras.clone();
        self.0.tell(|listener| listener.on_extras_changed(&extras));
        Ok(())
    }

    fn set_rating_type(&self, _: Caller, kind: i32) -> Result<()> {
        self.0.shown.lock().rating_kind = kind;
        Ok(())
    }

    fn set_playback_to_local(&self, _: Caller, attributes: Option<AudioAttributes>) -> Result<()> {
        self.0.shown.lock().attributes = attributes;
        Ok(())
    }

    fn send_event(&self, _: Caller, event: Option<String>, data: Option<Bundle>) -> Result<()> {
        self.0.tell(|listener| listener.on_event(&event, &data));
        Ok(())
    }
}

/// How others see and steer a session.
struct Controller(Arc<Session>);

macro_rules! forwarded {
    ($($method:ident => $callback:ident($($name:ident: $kind:ty),*);)*) => {
        $(fn $method(&self, caller: Caller, package: Option<String> $(, $name: $kind)*) -> Result<()> {
            let (process, user) = (caller.process, caller.user as i32);
            self.0.callback.$callback(&package, &process, &user $(, &$name)*)
        })*
    };
}

impl ISessionController for Controller {
    forwarded! {
        prepare => on_prepare();
        prepare_from_media_id => on_prepare_from_media_id(media: Option<String>, extras: Option<Bundle>);
        prepare_from_search => on_prepare_from_search(query: Option<String>, extras: Option<Bundle>);
        prepare_from_uri => on_prepare_from_uri(uri: Option<Uri>, extras: Option<Bundle>);
        play => on_play();
        play_from_media_id => on_play_from_media_id(media: Option<String>, extras: Option<Bundle>);
        play_from_search => on_play_from_search(query: Option<String>, extras: Option<Bundle>);
        play_from_uri => on_play_from_uri(uri: Option<Uri>, extras: Option<Bundle>);
        skip_to_queue_item => on_skip_to_track(item: i64);
        pause => on_pause();
        stop => on_stop();
        next => on_next();
        previous => on_previous();
        fast_forward => on_fast_forward();
        rewind => on_rewind();
        seek_to => on_seek_to(position: i64);
        rate => on_rate(rating: Option<Rating>);
        set_playback_speed => on_set_playback_speed(speed: f32);
        send_custom_action => on_custom_action(action: Option<String>, arguments: Option<Bundle>);
    }

    fn register_callback(
        &self,
        _: Caller,
        _: Option<String>,
        listener: Option<Binder>,
    ) -> Result<()> {
        let listener = listener.map(ISessionControllerCallbackProxy);
        self.0.shown.lock().listeners.extend(listener);
        Ok(())
    }

    fn unregister_callback(&self, _: Caller, listener: Option<Binder>) -> Result<()> {
        self.0
            .shown
            .lock()
            .listeners
            .retain(|known| Some(&known.0) != listener.as_ref());
        Ok(())
    }

    fn get_package_name(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some(self.0.package.clone()))
    }

    fn get_tag(&self, _: Caller) -> Result<Option<String>> {
        Ok(self.0.tag.clone())
    }

    fn get_session_info(&self, _: Caller) -> Result<Option<Bundle>> {
        Ok(Some(self.0.information.clone()))
    }

    fn get_launch_pending_intent(&self, _: Caller) -> Result<Option<IntentTarget>> {
        Ok(self.0.shown.lock().launcher.clone())
    }

    fn get_flags(&self, _: Caller) -> Result<i64> {
        Ok(self.0.shown.lock().flags.into())
    }

    fn get_volume_attributes(&self, _: Caller) -> Result<Option<PlaybackInfo>> {
        const LOCAL: i32 = 1;
        const ABSOLUTE: i32 = 2;
        const MOST: i32 = 15;
        Ok(Some(PlaybackInfo {
            kind: LOCAL,
            volume_control: ABSOLUTE,
            most_volume: MOST,
            volume: MOST,
            attributes: Some(self.0.shown.lock().attributes.clone().unwrap_or_default()),
            volume_control_name: None,
        }))
    }

    fn get_metadata(&self, _: Caller) -> Result<Option<MediaMetadata>> {
        Ok(self.0.shown.lock().metadata.clone())
    }

    fn get_playback_state(&self, _: Caller) -> Result<Option<PlaybackState>> {
        Ok(self.0.shown.lock().state.clone())
    }

    fn get_queue_title(&self, _: Caller) -> Result<Option<rikka_android_binder::CharSequence>> {
        let title = self.0.shown.lock().queue_title.clone();
        Ok(title.map(|title| rikka_android_binder::CharSequence(Some(title))))
    }

    fn get_extras(&self, _: Caller) -> Result<Option<Bundle>> {
        Ok(self.0.shown.lock().extras.clone())
    }

    fn get_rating_type(&self, _: Caller) -> Result<i32> {
        Ok(self.0.shown.lock().rating_kind)
    }
}

pub(crate) struct SessionManager(pub(crate) Arc<System>);

impl ISessionManager for SessionManager {
    fn create_session(
        &self,
        caller: Caller,
        package: Option<String>,
        _: Option<String>,
        callback: Option<Binder>,
        tag: Option<String>,
        information: Option<Bundle>,
        _: i32,
    ) -> Result<Option<Binder>> {
        let (Some(package), Some(callback)) = (package, callback) else {
            return Err(Error::Parcel);
        };
        let session = Arc::new(Session {
            system: Arc::downgrade(&self.0),
            package,
            owner: caller,
            tag,
            information: information.unwrap_or_default(),
            callback: ISessionCallbackProxy(callback),
            shown: Mutex::default(),
        });
        tracing::debug!(
            package = session.package,
            user = session.owner.user,
            "app plays something"
        );
        Ok(Some(Binder::new(ISessionServer(Owner(session)))))
    }

    fn is_trusted(&self, _: Caller, _: Option<String>, _: i32, _: i32) -> Result<bool> {
        Ok(true)
    }
}
