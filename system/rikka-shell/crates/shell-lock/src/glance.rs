use std::sync::Arc;
use std::time::SystemTime;

use rikka_battery::Charge;
use rikka_mpris::{Abilities, Control, Player, PlayerId, Status, Track};
use rikka_settings::session::lock::{MEDIA_DEFAULT, WEATHER_DEFAULT};
use rikka_ui::{MaterialSymbol, State, motion, skip_view, stream};
use rikka_weather::{Now, Report, TemperatureUnit};
use shell_feeds::{Cover, Feeds, cover, symbols};

const WHOLE: f32 = 100.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shows {
    pub(crate) weather: bool,
    pub(crate) media: bool,
}

impl Default for Shows {
    fn default() -> Shows {
        Shows {
            weather: WEATHER_DEFAULT,
            media: MEDIA_DEFAULT,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Song {
    player: PlayerId,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) cover: Cover,
    pub(crate) playing: bool,
    pub(crate) abilities: Abilities,
}

impl Song {
    fn of(player: &Player) -> Song {
        let track = player.track.as_ref();
        Song {
            player: player.id.clone(),
            title: player.title().to_owned(),
            artist: track.and_then(Track::artist),
            cover: cover(track),
            playing: player.is_playing(),
            abilities: player.abilities,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Battery {
    pub(crate) symbol: MaterialSymbol,
    pub(crate) charge: f32,
}

impl Battery {
    fn noteworthy(state: &rikka_battery::State) -> Option<Battery> {
        let reading = state
            .main
            .filter(|reading| reading.state == Charge::Charging || state.runs_low())?;
        Some(Battery {
            symbol: symbols::battery(&reading),
            charge: (reading.charge * WHOLE).round() / WHOLE,
        })
    }
}

#[derive(Debug, State)]
pub(crate) struct Glance {
    feeds: Feeds,
    shows: Shows,
    report: Option<Arc<Report>>,
    unit: TemperatureUnit,
    battery: Option<Battery>,
    song: Option<Song>,
}

impl Glance {
    #[must_use]
    pub(crate) fn new(feeds: Feeds, shows: Shows) -> Glance {
        Glance {
            unit: feeds.scale.get(),
            feeds,
            shows,
            report: None,
            battery: None,
            song: None,
        }
    }

    pub(crate) fn start(&mut self) {
        let services = self.feeds.services.clone();
        self.battery = Battery::noteworthy(&services.battery().state());
        stream(services.battery().changes(), Glance::on_battery);
        if self.shows.weather {
            self.report = services.weather().state().report;
            stream(services.weather().changes(), Glance::on_weather);
            stream(
                self.feeds.scale.changes(),
                |glance: &mut Glance, unit: TemperatureUnit| glance.unit = unit,
            );
        }
        if self.shows.media {
            self.song = self.heard(&services.media().state());
            stream(services.media().changes(), Glance::on_media);
        }
    }

    #[must_use]
    pub(crate) fn weather(&self) -> Option<&Now> {
        self.report
            .as_ref()
            .filter(|report| !report.is_stale(SystemTime::now()))
            .map(|report| &report.now)
    }

    #[must_use]
    pub(crate) fn unit(&self) -> TemperatureUnit {
        self.unit
    }

    #[must_use]
    pub(crate) fn battery(&self) -> Option<Battery> {
        self.battery
    }

    #[must_use]
    pub(crate) fn song(&self) -> Option<&Song> {
        self.song.as_ref()
    }

    pub(crate) fn control(&mut self, control: Control) {
        skip_view();
        if let Some(song) = &self.song {
            self.feeds.services.media().control(&song.player, control);
        }
    }

    fn on_battery(&mut self, state: rikka_battery::State) {
        let battery = Battery::noteworthy(&state);
        if battery == self.battery {
            return skip_view();
        }
        motion::reshape();
        self.battery = battery;
    }

    fn on_weather(&mut self, state: rikka_weather::State) {
        if state.report == self.report {
            return skip_view();
        }
        motion::reshape();
        self.report = state.report;
    }

    fn on_media(&mut self, state: rikka_mpris::State) {
        let song = self.heard(&state);
        if song == self.song {
            return skip_view();
        }
        self.song = song;
    }

    fn heard(&self, state: &rikka_mpris::State) -> Option<Song> {
        state
            .active()
            .filter(|player| player.is_playing())
            .or_else(|| {
                let held = state.player(&self.song.as_ref()?.player)?;
                (held.status == Status::Paused).then_some(held)
            })
            .map(Song::of)
    }
}
