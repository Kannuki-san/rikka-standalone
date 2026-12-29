use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rikka_android_server::{Desk, Pick, Wish};
use rikka_android_session::Question;
use rikka_dialog::{Chooser, ChooserResponse, Filter};
use rikka_session::settings_app::{self, Section};
use rikka_types::WindowIdentifier;

const PROGRAM: &str = "rikka-android-desk";
const ASKS: &str = "--ask";

#[derive(Debug)]
pub(crate) struct Windows;

fn ask(question: &Question, over: Option<&str>) -> io::Result<Vec<usize>> {
    let output = Command::new(rikka_open::companion(PROGRAM))
        .arg(ASKS)
        .arg(serde_json::to_string(question)?)
        .args(over)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()?;
    match output.stdout.is_empty() {
        true => Ok(Vec::new()),
        false => Ok(serde_json::from_slice(&output.stdout)?),
    }
}

fn section_of(action: &str) -> Section {
    let name = action.trim_start_matches("android.settings.");
    match name {
        "WIFI_SETTINGS"
        | "WIRELESS_SETTINGS"
        | "VPN_SETTINGS"
        | "DATA_ROAMING_SETTINGS"
        | "panel.action.INTERNET_CONNECTIVITY" => Section::Network,
        "BLUETOOTH_SETTINGS" => Section::Bluetooth,
        "SOUND_SETTINGS" | "panel.action.VOLUME" => Section::Audio,
        "DISPLAY_SETTINGS" => Section::Displays,
        "NIGHT_DISPLAY_SETTINGS" => Section::NightLight,
        "LOCALE_SETTINGS" => Section::Language,
        "DATE_SETTINGS" => Section::DateTime,
        "BATTERY_SAVER_SETTINGS" => Section::Power,
        "INPUT_METHOD_SETTINGS" | "HARD_KEYBOARD_SETTINGS" => Section::Keyboard,
        "SECURITY_SETTINGS" => Section::Lock,
        "NOTIFICATION_SETTINGS" | "ALL_APPS_NOTIFICATION_SETTINGS" => Section::Notifications,
        "DEVICE_INFO_SETTINGS" => Section::System,
        _ => Section::AndroidApps,
    }
}

fn chooser(pick: &Pick) -> Chooser {
    match &pick.wish {
        Wish::Files { types, is_several } => {
            let chooser = Chooser::open(&pick.title).multiple(*is_several);
            let is_any = |kind: &String| kind == "*/*";
            if types.is_empty() || types.iter().any(is_any) {
                return chooser;
            }
            let filter = Filter::named(types.join(", "));
            chooser.filter(types.iter().fold(filter, Filter::mime_type))
        }
        Wish::Folder => Chooser::open(&pick.title).directory(true),
        Wish::NewFile { name } => Chooser::save(&pick.title).current_name(name),
    }
}

impl Desk for Windows {
    fn ask(&self, question: &Question, over: Option<&str>) -> Vec<usize> {
        ask(question, over).unwrap_or_else(|error| {
            tracing::error!(%error, "failed to ask the person");
            Vec::new()
        })
    }

    fn open(&self, address: &str) -> io::Result<()> {
        rikka_open::open_link(address).map_err(io::Error::other)
    }

    fn open_settings(&self, action: &str) -> io::Result<()> {
        let section = section_of(action);
        let mut settings = Command::new(rikka_open::companion(settings_app::PROGRAM));
        rikka_open::spawn_detached(settings.arg(section.slug()))
            .map(drop)
            .map_err(io::Error::other)
    }

    fn open_file(&self, file: &Path) -> io::Result<()> {
        rikka_open::open(&file.to_string_lossy()).map_err(io::Error::other)
    }

    fn pick(&self, pick: &Pick) -> Vec<PathBuf> {
        let over = pick.over.clone().map(WindowIdentifier::Wayland);
        match chooser(pick).parent(over).run() {
            Ok(ChooserResponse::Files(files)) => files,
            Ok(ChooserResponse::Cancelled) => Vec::new(),
            Err(error) => {
                tracing::error!(%error, "failed to have the person pick files");
                Vec::new()
            }
        }
    }
}
