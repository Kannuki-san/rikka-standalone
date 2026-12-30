use std::path::PathBuf;

use rikka_dirs::{Paths, UserDir, UserDirs};
use rikka_nt_home::{Home, Installation, OlderWindows, Settings, session_folder};
use rikka_nt_kernel::subsystem::{RegistryRoot, RegistryValue, ValueData};
use rikka_nt_kernel::{Chooser, Foundation, Language, Preferences, SharedFolder};

const ROOT_VARIABLE: &str = "RIKKA_NT_ROOT";

pub(crate) struct Place {
    pub(crate) root: PathBuf,
    pub(crate) base: Option<Foundation>,
    pub(crate) runtime: PathBuf,
    pub(crate) choices: Option<Choices>,
    pub(crate) values: Vec<RegistryValue>,
    pub(crate) has_dlss: bool,
    pub(crate) folders: Vec<SharedFolder>,
}

impl Place {
    pub(crate) fn find(paths: &Paths) -> Result<Self, Box<dyn std::error::Error>> {
        if let Some(root) = std::env::var_os(ROOT_VARIABLE) {
            let transient = paths.runtime_dir().unwrap_or(paths.cache_dir());
            return Ok(Self {
                root: root.into(),
                base: None,
                runtime: transient.join("nt"),
                choices: None,
                values: Vec::new(),
                has_dlss: true,
                folders: Vec::new(),
            });
        }
        let home = Home::of_person(paths);
        let installation = home.begin()?;
        let base = installation
            .base
            .as_ref()
            .ok_or(rikka_nt_home::Error::NotInstalled)?;
        Ok(Self {
            root: installation.drive_folder(),
            base: Some(Foundation {
                drive: base.drive(),
                descriptors: base.descriptors(),
                removed: installation.removed(),
            }),
            runtime: session_folder(paths),
            values: language_values(&installation),
            has_dlss: installation.config.settings.dlss,
            folders: shared_folders(),
            choices: Some(Choices { home }),
        })
    }
}

fn shared_folders() -> Vec<SharedFolder> {
    const FOLDERS: [(UserDir, &str); 6] = [
        (UserDir::Desktop, "Desktop"),
        (UserDir::Documents, "Documents"),
        (UserDir::Downloads, "Downloads"),
        (UserDir::Music, "Music"),
        (UserDir::Pictures, "Pictures"),
        (UserDir::Videos, "Videos"),
    ];
    let known = UserDirs::load();
    let folder = |(which, name)| {
        known
            .path(which)
            .map(|folder| SharedFolder { name, folder })
    };
    FOLDERS.into_iter().filter_map(folder).collect()
}

pub(crate) struct Choices {
    home: Home,
}

impl Choices {
    fn installation(&self) -> Option<Installation> {
        self.home
            .read()
            .inspect_err(|error| tracing::warn!(%error, "failed to read settings"))
            .ok()
    }
}

impl Chooser for Choices {
    fn knows(&self, program: &str) -> bool {
        let installation = self.installation();
        installation.is_some_and(|known| known.config.settings_of(program).is_some())
    }

    fn preferences(&self, program: Option<&str>) -> Preferences {
        let Some(Installation { config, .. }) = self.installation() else {
            return Preferences::default();
        };
        let own = program.and_then(|program| config.settings_of(program));
        preferences(&own.map_or_else(|| config.settings.clone(), |own| config.settings.with(own)))
    }

    fn language(&self, number: u16) -> Option<Language> {
        rikka_nt_home::Language::from_number(number).map(language)
    }
}

fn language(language: rikka_nt_home::Language) -> Language {
    let [ansi, oem] = language.code_pages();
    Language {
        locale: language.number().into(),
        ansi,
        oem,
    }
}

fn card(place: &str) -> Option<[u8; 3]> {
    let mut parts = place.split([':', '.']).skip(1);
    let mut number = || u8::from_str_radix(parts.next()?, 16).ok();
    Some([number()?, number()?, number()?])
}

fn preferences(settings: &Settings) -> Preferences {
    let variables = settings.variables.iter();
    let modes = settings.compatibility.map(OlderWindows::layer);
    Preferences {
        language: settings.language.map(language),
        scale: settings.scale.map(|percent| f64::from(percent) / 100.0),
        card: settings.gpu.as_deref().and_then(card),
        has_hdr: settings.hdr,
        has_reflex: settings.reflex,
        frame_limit: settings.frame_limit,
        shows_frame_rate: settings.shows_frame_rate,
        variables: variables
            .map(|variable| (variable.name.clone(), variable.value.clone()))
            .collect(),
        modes: modes.unwrap_or_default().to_owned(),
    }
}

fn language_values(installation: &Installation) -> Vec<RegistryValue> {
    const INTERNATIONAL: &str = "Control Panel\\International";
    const CODE_PAGE: &str = "SYSTEM\\CurrentControlSet\\Control\\Nls\\CodePage";
    let installed = || {
        let base = installation.base.as_ref()?;
        rikka_nt_home::Language::from_tag(&base.manifest.language)
    };
    let chosen = installation.config.settings.language;
    let Some(language) = chosen.or_else(installed) else {
        return Vec::new();
    };
    let person = |name: &'static str, text: String| RegistryValue {
        root: RegistryRoot::Person,
        key: INTERNATIONAL.to_owned(),
        name,
        data: ValueData::Text(text),
    };
    let machine = |name: &'static str, page: u16| RegistryValue {
        root: RegistryRoot::Machine,
        key: CODE_PAGE.to_owned(),
        name,
        data: ValueData::Text(page.to_string()),
    };
    let [ansi, oem] = language.code_pages();
    vec![
        machine("ACP", ansi),
        machine("OEMCP", oem),
        person("Locale", format!("{:08X}", language.number())),
        person("LocaleName", language.tag().to_owned()),
    ]
}
