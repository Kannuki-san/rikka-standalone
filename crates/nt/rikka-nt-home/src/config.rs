use serde::{Deserialize, Serialize};

use crate::language::Language;

/// An older Windows programs may take this one for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OlderWindows {
    #[serde(rename = "8")]
    Eight,
    #[serde(rename = "7")]
    Seven,
    Vista,
    Xp,
}

impl OlderWindows {
    pub const ALL: [Self; 4] = [Self::Eight, Self::Seven, Self::Vista, Self::Xp];

    /// What Microsoft calls the compatibility mode.
    #[must_use]
    pub fn layer(self) -> &'static str {
        match self {
            Self::Eight => "WIN8RTM",
            Self::Seven => "WIN7RTM",
            Self::Vista => "VISTASP2",
            Self::Xp => "WINXPSP3",
        }
    }
}

/// A variable of the environment programs start with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

/// What the person chose for all programs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// How large programs show everything, in percent; none as the display
    /// wants it.
    pub scale: Option<u32>,
    /// The graphics card programs get first, by its place such as
    /// `0000:01:00.0`; none for the strongest.
    pub gpu: Option<String>,
    pub hdr: bool,
    pub dlss: bool,
    pub reflex: bool,
    /// How many pictures a program shows in a second at most.
    pub frame_limit: Option<u32>,
    /// Whether how many it shows is written over them.
    pub shows_frame_rate: bool,
    /// Whether the machine runs at full speed while programs do.
    pub performance_mode: bool,
    /// None for the one Windows was installed in.
    pub language: Option<Language>,
    /// The Windows programs are told they run on; none for the one they do.
    pub compatibility: Option<OlderWindows>,
    pub variables: Vec<Variable>,
    pub detailed_log: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale: None,
            gpu: None,
            hdr: true,
            dlss: true,
            reflex: true,
            frame_limit: None,
            shows_frame_rate: false,
            performance_mode: true,
            language: None,
            compatibility: None,
            variables: Vec::new(),
            detailed_log: false,
        }
    }
}

/// What the person chose for one program and those it starts; nothing where it
/// is as for all.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ProgramSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reflex: Option<bool>,
    /// No limit for this program where it is 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shows_frame_rate: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<OlderWindows>,
    /// Come after those for all programs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
}

impl ProgramSettings {
    /// Whether everything is as for all programs.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Settings {
    /// What counts for a program with settings of its own.
    #[must_use]
    pub fn with(&self, own: &ProgramSettings) -> Self {
        let mut settings = self.clone();
        settings.gpu = own.gpu.clone().or(settings.gpu);
        settings.hdr = own.hdr.unwrap_or(settings.hdr);
        settings.reflex = own.reflex.unwrap_or(settings.reflex);
        settings.frame_limit = own.frame_limit.or(settings.frame_limit);
        settings.frame_limit = settings.frame_limit.filter(|limit| *limit > 0);
        settings.shows_frame_rate = own.shows_frame_rate.unwrap_or(settings.shows_frame_rate);
        settings.performance_mode = own.performance_mode.unwrap_or(settings.performance_mode);
        settings.language = own.language.or(settings.language);
        settings.compatibility = own.compatibility.or(settings.compatibility);
        settings.variables.extend(own.variables.iter().cloned());
        settings
    }
}

/// What starts a program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProgramTarget {
    /// Its file, as Windows names it.
    Executable(String),
    /// An address another program opens, as a store has them for its games.
    Address(String),
}

impl ProgramTarget {
    #[must_use]
    pub fn executable(&self) -> Option<&str> {
        match self {
            Self::Executable(executable) => Some(executable),
            Self::Address(_) => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Executable(text) | Self::Address(text) => text,
        }
    }

    pub(crate) fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Executable(one), Self::Executable(other)) => one.eq_ignore_ascii_case(other),
            (one, other) => one == other,
        }
    }
}

/// How a program came to be listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProgramOrigin {
    /// The person added it.
    Added,
    /// It has a shortcut in the start menu or on the desktop, and goes with
    /// that.
    StartMenu,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub target: ProgramTarget,
    pub arguments: String,
    pub working_folder: Option<String>,
    pub origin: ProgramOrigin,
    pub is_hidden: bool,
    /// Whether the launcher of the desktop lists it.
    pub is_in_launcher: bool,
    pub play_seconds: u64,
    pub last_played: Option<i64>,
    pub settings: ProgramSettings,
}

/// What is known of the Windows of a person besides its files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The installed Windows drive C: was made from.
    pub base: Option<String>,
    /// Whether Windows has made the person an account.
    pub is_ready: bool,
    /// Whether drive C: has got what most programs count on.
    pub has_runtimes: bool,
    pub settings: Settings,
    pub programs: Vec<Program>,
    /// What of the programs Windows starts at logon starts with the session.
    pub startup: Vec<String>,
}

impl Config {
    #[must_use]
    pub fn program(&self, id: &str) -> Option<&Program> {
        self.programs.iter().find(|program| program.id == id)
    }

    /// The settings of a program by its file, as Windows names it.
    #[must_use]
    pub fn settings_of(&self, executable: &str) -> Option<&ProgramSettings> {
        let is_meant = |known: &&Program| {
            let own = known.target.executable();
            own.is_some_and(|own| own.eq_ignore_ascii_case(executable))
                && !known.settings.is_empty()
        };
        self.programs
            .iter()
            .find(is_meant)
            .map(|known| &known.settings)
    }

    pub fn program_mut(&mut self, id: &str) -> Option<&mut Program> {
        self.programs.iter_mut().find(|program| program.id == id)
    }

    /// Lists a program the person chose, and returns its identifier.
    pub fn add_program(&mut self, name: &str, executable: String, arguments: String) -> String {
        let target = ProgramTarget::Executable(executable);
        let known = self
            .programs
            .iter()
            .find(|known| known.runs(&target, &arguments));
        if let Some(known) = known {
            return known.id.clone();
        }
        self.insert(Program {
            id: String::new(),
            name: name.to_owned(),
            target,
            arguments,
            working_folder: None,
            origin: ProgramOrigin::Added,
            is_hidden: false,
            is_in_launcher: true,
            play_seconds: 0,
            last_played: None,
            settings: ProgramSettings::default(),
        })
    }

    pub(crate) fn insert(&mut self, program: Program) -> String {
        let id = unique(&slug(&program.name, "program"), |id| {
            self.program(id).is_some()
        });
        self.programs.push(Program {
            id: id.clone(),
            ..program
        });
        id
    }
}

impl Program {
    /// Whether it is the one with this target and these arguments.
    #[must_use]
    pub fn runs(&self, target: &ProgramTarget, arguments: &str) -> bool {
        self.target.is_same(target) && self.arguments == arguments
    }
}

pub(crate) fn slug(name: &str, fallback: &str) -> String {
    const LONGEST: usize = 48;
    let mut slug = String::new();
    for letter in name.chars().flat_map(char::to_lowercase) {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(LONGEST);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        fallback.to_owned()
    } else {
        slug.to_owned()
    }
}

pub(crate) fn unique(base: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let numbered = (2_u64..).map(|number| format!("{base}-{number}"));
    std::iter::once(base.to_owned())
        .chain(numbered)
        .find(|candidate| !is_taken(candidate))
        .unwrap_or_default()
}
