use std::sync::OnceLock;

use rikka_nt_shared::Private;

use crate::process::Process;

static CHOOSER: OnceLock<Box<dyn Chooser>> = OnceLock::new();
static USUAL: OnceLock<Preferences> = OnceLock::new();
static OWN: OnceLock<Preferences> = OnceLock::new();

/// A language with the code pages of its texts that are not Unicode.
#[derive(Clone, Copy, Debug)]
pub struct Language {
    /// `LCID`.
    pub locale: u32,
    pub ansi: u16,
    /// The one of consoles.
    pub oem: u16,
}

/// What the person chose for programs.
#[derive(Clone, Debug)]
pub struct Preferences {
    /// How large programs that adapt to it show everything, where 1 is usual;
    /// else as large as the display wants it.
    pub scale: Option<f64>,
    /// The language of the person's programs, else the one Windows was
    /// installed in. Without it, a program whose own texts need other code
    /// pages gets those.
    pub language: Option<Language>,
    /// The card that comes first, by its bus, device and function.
    pub card: Option<[u8; 3]>,
    /// Whether programs may show colours brighter than usual ones.
    pub has_hdr: bool,
    /// Whether programs may be held back for the sake of short delays.
    pub has_reflex: bool,
    /// How many pictures a window or surface shows in a second at most.
    pub frame_limit: Option<u32>,
    /// Whether how many it shows is written over them.
    pub shows_frame_rate: bool,
    /// Variables of the environment besides those of Windows.
    pub variables: Vec<(String, String)>,
    /// The compatibility modes to run in, as `__COMPAT_LAYER` names them.
    pub modes: String,
}

/// Knows what the person chose. It is asked anew for every program, so what
/// they change counts from the next one on.
pub trait Chooser: Send + Sync {
    /// Whether a program has preferences of its own, by its path as Windows has
    /// it.
    fn knows(&self, program: &str) -> bool;

    /// The preferences of a program that has its own, or else the usual ones.
    fn preferences(&self, program: Option<&str>) -> Preferences;

    /// The language of a number, as `LCID`.
    fn language(&self, number: u16) -> Option<Language>;
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            scale: None,
            language: None,
            card: None,
            has_hdr: true,
            has_reflex: true,
            frame_limit: None,
            shows_frame_rate: false,
            variables: Vec::new(),
            modes: String::new(),
        }
    }
}

/// Has somebody be asked for the session this process starts, if it does. That
/// comes before anything else asks for preferences.
pub fn choose_preferences(chooser: impl Chooser + 'static) {
    let _ = CHOOSER.set(Box::new(chooser));
}

/// What the person chose for the program of this process.
pub fn preferences() -> &'static Preferences {
    OWN.get().unwrap_or_else(|| {
        USUAL.get_or_init(|| {
            let _private = Private::enter();
            CHOOSER
                .get()
                .map_or_else(Preferences::default, |chooser| chooser.preferences(None))
        })
    })
}

pub(crate) fn origin_of(program: &str, starter: Option<&Process>) -> Option<String> {
    let chooser = CHOOSER.get()?;
    if chooser.knows(program) {
        let _shared = Private::leave();
        return Some(program.to_owned());
    }
    starter?.preferred.clone()
}

pub(crate) fn adopt(program: Option<&str>) {
    let _private = Private::enter();
    if let Some(chooser) = CHOOSER.get() {
        let _ = OWN.set(chooser.preferences(program));
    }
}

pub(crate) fn language_of_number(number: u16) -> Option<Language> {
    let _private = Private::enter();
    CHOOSER.get()?.language(number)
}

pub(crate) fn preferences_of(program: &str) -> Preferences {
    let _private = Private::enter();
    CHOOSER.get().map_or_else(Preferences::default, |chooser| {
        chooser.preferences(chooser.knows(program).then_some(program))
    })
}
