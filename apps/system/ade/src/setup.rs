use std::path::PathBuf;
use std::time::Duration;

use ade_browser::Engine;
use ade_config::Config;
use ade_stage::{AgentProgram, Embedding, Installed};
use ade_web::Web;
use rikka_appearance::Appearance;
use rikka_assist::Apps;
use rikka_clipboard::Clipboard;
use rikka_embed::{Embed, EmbedBuilder, KeyboardLayout};
use rikka_ime::Keymap;
use rikka_llm_accounts::Llm;
use rikka_settings::seam::Preferences;
use rikka_settings::session::ime;
use rikka_widgets::Ratio;

use crate::project::CANVAS;

const BROWSER_PROFILE: &str = "rikka-ade/browser";

const STUDIO: &str = "rikka-ade-studio";

const CONFINED: &str = "--confined";

const WORKSHOPS: [&str; 3] = ["model", "picture", "video"];

const BROWSER_LINGER: Duration = Duration::from_secs(2 * 60);

#[derive(Debug)]
pub(crate) struct Setup {
    pub(crate) llm: Llm,
    pub(crate) config: Config,
    pub(crate) work_share: Ratio,
    pub(crate) apps: Apps,
    pub(crate) engine: Engine,
    pub(crate) installed: Installed,
    pub(crate) embedding: Embedding,
    pub(crate) web: Web,
}

impl Setup {
    pub(crate) fn load() -> Setup {
        let apps = Apps::watch();
        let config = Config::load();
        Setup {
            llm: Llm::load(),
            work_share: Ratio::new(config.work_share()),
            config,
            engine: engine(),
            installed: Installed::discover(workshops(), apps.clone()),
            embedding: Embedding::new(embed),
            web: Web::new(),
            apps,
        }
    }
}

fn workshops() -> Vec<AgentProgram> {
    let studio = rikka_open::companion(STUDIO);
    WORKSHOPS
        .iter()
        .map(|workshop| {
            AgentProgram::new(&studio)
                .argument(*workshop)
                .confined_by(CONFINED)
        })
        .collect()
}

fn engine() -> Engine {
    let folder: Option<PathBuf> = rikka_dirs::data_home().map(|home| home.join(BROWSER_PROFILE));
    let downloads = rikka_dirs::UserDirs::load().downloads();
    Engine::new(
        folder,
        Some(downloads),
        BROWSER_LINGER,
        |builder, preferences| {
            let dark = Appearance::current().theme().is_dark();
            builder
                .language(rikka_i18n::current_locale().to_string())
                .preferences(preferences.dark(dark))
        },
    )
    .expect("the system starts threads for the agents' browser")
}

fn embed() -> EmbedBuilder {
    let (width, height) = CANVAS;
    let builder = Embed::builder()
        .keyboard(keyboard())
        .at_least(width, height);
    match Clipboard::connect() {
        Ok(clipboard) => builder.clipboard(clipboard),
        Err(error) => {
            tracing::warn!(%error, "the agent's apps go without the clipboard");
            builder
        }
    }
}

fn keyboard() -> KeyboardLayout {
    let preferences = Preferences::open(ime::schema());
    let options: String = preferences.get(ime::OPTIONS);
    let keymap = Keymap::from_sources(
        &preferences.get::<Vec<_>>(ime::SOURCES),
        preferences.get::<String>(ime::MODEL),
        Some(options),
    );
    KeyboardLayout {
        layout: keymap.layout,
        variant: keymap.variant,
        model: keymap.model,
        options: keymap.options,
    }
}
