use rikka_nt_kernel::subsystem::{
    from_utf16_bytes, registry_value, user_registry_key, windows_file, windows_image,
};

use super::files::Animation;
use crate::text::NameOrAtom;

const SIZE: i32 = 32;

struct Standard {
    number: u16,
    name: &'static str,
    resource: u16,
}

const fn standard(number: u16, name: &'static str, resource: u16) -> Standard {
    Standard {
        number,
        name,
        resource,
    }
}

const POINTERS: [Standard; 17] = [
    standard(32512, "Arrow", 100),
    standard(32513, "IBeam", 101),
    standard(32514, "Wait", 102),
    standard(32515, "Crosshair", 103),
    standard(32516, "UpArrow", 104),
    standard(32642, "SizeNWSE", 105),
    standard(32643, "SizeNESW", 106),
    standard(32644, "SizeWE", 107),
    standard(32645, "SizeNS", 108),
    standard(32646, "SizeAll", 109),
    standard(32648, "No", 110),
    standard(32650, "AppStarting", 111),
    standard(32651, "Help", 112),
    standard(32631, "NWPen", 113),
    standard(32649, "Hand", 114),
    standard(32671, "Pin", 115),
    standard(32672, "Person", 116),
];

const ICONS: [(u16, u16); 7] = [
    (32512, 100),
    (32513, 103),
    (32514, 102),
    (32515, 101),
    (32516, 104),
    (32517, 105),
    (32518, 106),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Picture {
    Pointer(u16),
    Icon(u16, i32),
}

pub(super) fn is_standard_module(module: &str) -> bool {
    let file = module.rsplit('\\').next().unwrap_or(module);
    file.is_empty()
        || file.eq_ignore_ascii_case("user32")
        || file.eq_ignore_ascii_case("user32.dll")
}

impl Picture {
    pub(super) fn of(name: &NameOrAtom, icon_width: Option<u32>) -> Option<Self> {
        let NameOrAtom::Atom(number) = *name else {
            return None;
        };
        match icon_width {
            None => {
                let is_known = POINTERS.iter().any(|pointer| pointer.number == number);
                is_known.then_some(Self::Pointer(number))
            }
            Some(width) => {
                let is_known = ICONS.iter().any(|(known, _)| *known == number);
                let width = if width == 0 { SIZE } else { width as i32 };
                is_known.then_some(Self::Icon(number, width))
            }
        }
    }

    pub(super) fn number(self) -> u16 {
        match self {
            Self::Pointer(number) | Self::Icon(number, _) => number,
        }
    }

    pub(super) fn load(self) -> Option<Animation> {
        match self {
            Self::Pointer(number) => load_pointer(number),
            Self::Icon(number, width) => {
                let (_, resource) = ICONS.iter().find(|(known, _)| *known == number)?;
                let image = windows_image("System32\\user32.dll")?;
                Animation::icon_from_module(&image, *resource, width)
            }
        }
    }
}

fn load_pointer(number: u16) -> Option<Animation> {
    let pointer = POINTERS.iter().find(|pointer| pointer.number == number)?;
    from_scheme(pointer.name).or_else(|| {
        let image = windows_image("System32\\user32.dll")?;
        Animation::from_module(&image, pointer.resource, SIZE)
    })
}

fn from_scheme(name: &str) -> Option<Animation> {
    const ROOTS: [&str; 3] = ["%systemroot%\\", "%windir%\\", "c:\\windows\\"];
    let (_, data) = registry_value(&user_registry_key("Control Panel\\Cursors"), name)?;
    let path = from_utf16_bytes(&data).ok()?;
    let path = path.trim_end_matches('\0');
    let relative = ROOTS.iter().find_map(|root| {
        let (start, rest) = path.split_at_checked(root.len())?;
        start.eq_ignore_ascii_case(root).then_some(rest)
    })?;
    let bytes = std::fs::read(windows_file(relative))
        .inspect_err(|error| tracing::warn!(path, "failed to read pointer: {error}"))
        .ok()?;
    Animation::from_file(&bytes, SIZE)
}
