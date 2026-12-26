use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::registry::Registry;
use crate::session::Session;
use crate::text::{from_utf16_bytes, to_utf16_bytes};

const ZONES: &str =
    "\\REGISTRY\\MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Time Zones";
const CHOSEN: &str = "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation";
const TICKS_PER_MINUTE: i64 = 600_000_000;

type Moment = [u16; 8];

#[derive(Clone, Debug, Default)]
pub(crate) struct Season {
    pub(crate) name: String,
    pub(crate) bias: i32,
    pub(crate) start: Moment,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TimeZone {
    pub(crate) key: String,
    pub(crate) bias: i32,
    pub(crate) standard: Season,
    pub(crate) daylight: Season,
    pub(crate) is_daylight: bool,
}

fn offset_at(seconds: i64) -> (i32, bool) {
    let mut local = MaybeUninit::<libc::tm>::zeroed();
    let local = unsafe {
        libc::localtime_r(&raw const seconds, local.as_mut_ptr());
        local.assume_init()
    };
    (-(local.tm_gmtoff / 60) as i32, local.tm_isdst > 0)
}

fn place() -> Option<String> {
    const FOLDER: &str = "zoneinfo/";
    let path = std::env::var("TZ")
        .ok()
        .filter(|zone| !zone.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::fs::canonicalize("/etc/localtime").ok())?;
    let path = path.to_str()?;
    let name = path.split_once(FOLDER).map_or(path, |(_, name)| name);
    Some(name.to_owned())
}

fn mapped(place: &str) -> Option<String> {
    const TABLE: &str = "Windows\\Globalization\\Time Zone\\timezoneMapping.xml";
    let path = Session::current().volume.place(TABLE);
    let table = std::fs::read_to_string(&path)
        .inspect_err(|error| tracing::warn!("failed to read {}: {error}", path.display()))
        .ok()?;
    let table = rikka_xml::parse_lenient(table.trim_start_matches('\u{feff}'))?;
    let mut zones = table.children_named("MapTZ");
    let zone = zones.find(|zone| zone.attribute("TZID") == Some(place))?;
    Some(zone.attribute("WinID")?.to_owned())
}

fn read_rules(bytes: &[u8]) -> Option<(i32, [i32; 2], [Moment; 2])> {
    let half = |at: usize| Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let moment = |at: usize| {
        let units = bytes.get(at..at + 16)?.as_chunks().0;
        let mut moment = Moment::default();
        for (to, unit) in moment.iter_mut().zip(units) {
            *to = u16::from_le_bytes(*unit);
        }
        Some(moment)
    };
    Some((half(0)?, [half(4)?, half(8)?], [moment(12)?, moment(28)?]))
}

impl TimeZone {
    fn find(registry: &Registry) -> Self {
        const HALF_YEAR: i64 = 182 * 24 * 60 * 60;
        const YEAR_START: i64 = 1;
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Realtime).tv_sec;
        let (offset, is_daylight) = offset_at(now);
        let year_start = now - now % (2 * HALF_YEAR) + YEAR_START;
        let seasons = [year_start, year_start + HALF_YEAR].map(offset_at);
        let changes = seasons[0].0 != seasons[1].0;
        let standard_offset = seasons[0].0.max(seasons[1].0);
        let meant = place().and_then(|place| mapped(&place));
        let mut best: Option<(u32, Self)> = None;
        let zones = registry.open(None, ZONES).ok();
        let names = zones
            .as_ref()
            .and_then(|zones| zones.subkey_names().ok())
            .unwrap_or_default();
        for key in names.iter() {
            let Ok(zone) = registry.open(zones.as_ref(), key) else {
                continue;
            };
            let text = |name: &str| {
                let value = zone.value(name)?;
                let text = from_utf16_bytes(&value.data).ok()?;
                Some(text.trim_end_matches('\0').to_owned())
            };
            let rules = zone.value("TZI").and_then(|value| read_rules(&value.data));
            let Some((bias, biases, starts)) = rules else {
                continue;
            };
            if bias != standard_offset {
                continue;
            }
            let is_meant = meant.as_ref() == Some(key);
            let has_changes = starts[0][1] != 0;
            let score = u32::from(is_meant) * 2 + u32::from(has_changes == changes);
            if best.as_ref().is_some_and(|(known, _)| *known >= score) {
                continue;
            }
            let season = |index: usize, name: &str, resource: &str| Season {
                name: text(resource).or_else(|| text(name)).unwrap_or_default(),
                bias: biases[index],
                start: starts[index],
            };
            let found = Self {
                standard: season(0, "Std", "MUI_Std"),
                daylight: season(1, "Dlt", "MUI_Dlt"),
                key: key.clone(),
                bias,
                is_daylight,
            };
            best = Some((score, found));
        }
        best.map_or_else(
            || Self {
                key: "UTC".to_owned(),
                bias: offset,
                ..Self::default()
            },
            |(_, found)| found,
        )
    }

    pub(crate) fn current() -> &'static Self {
        static CURRENT: OnceLock<TimeZone> = OnceLock::new();
        CURRENT.get_or_init(|| Self::find(&Session::current().registry))
    }

    pub(crate) fn active_bias(&self) -> i32 {
        let season = if self.is_daylight {
            &self.daylight
        } else {
            &self.standard
        };
        self.bias + season.bias
    }

    pub(crate) fn active_bias_in_ticks(&self) -> i64 {
        i64::from(self.active_bias()) * TICKS_PER_MINUTE
    }

    pub(crate) fn id(&self) -> u32 {
        const UNKNOWN: u32 = 0;
        const STANDARD: u32 = 1;
        const DAYLIGHT: u32 = 2;
        match (self.standard.start[1], self.is_daylight) {
            (0, _) => UNKNOWN,
            (_, false) => STANDARD,
            (_, true) => DAYLIGHT,
        }
    }

    pub(crate) fn publish(&self, registry: &Registry) {
        const TEXT: u32 = 1;
        const BINARY: u32 = 3;
        const HALF: u32 = 4;
        let Ok(key) = registry.open(None, CHOSEN) else {
            return;
        };
        let text = |text: &str| to_utf16_bytes(&format!("{text}\0"));
        let half = |value: i32| value.to_le_bytes().to_vec();
        let moment = |moment: Moment| {
            moment
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        for (name, kind, data) in [
            ("Bias", HALF, half(self.bias)),
            ("ActiveTimeBias", HALF, half(self.active_bias())),
            ("StandardBias", HALF, half(self.standard.bias)),
            ("DaylightBias", HALF, half(self.daylight.bias)),
            ("StandardName", TEXT, text(&self.standard.name)),
            ("DaylightName", TEXT, text(&self.daylight.name)),
            ("StandardStart", BINARY, moment(self.standard.start)),
            ("DaylightStart", BINARY, moment(self.daylight.start)),
            ("TimeZoneKeyName", TEXT, text(&self.key)),
        ] {
            let is_same = key
                .value(name)
                .is_some_and(|value| value.kind == kind && value.data == data);
            if !is_same && let Err(status) = registry.set_value(&key, name.to_owned(), kind, data) {
                tracing::warn!(%status, name, "failed to publish time zone");
            }
        }
    }
}
