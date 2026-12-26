use rikka_xml::Element;

use crate::{Error, Identity, Result};

/// A class of windows a library registers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowClass {
    pub name: String,
    /// Whether the version of the assembly goes in front of the name.
    pub is_versioned: bool,
}

/// In which threads the objects of a class of the Windows Runtime may live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threading {
    Any,
    SingleThreaded,
    MultiThreaded,
}

/// A class of the Windows Runtime a library makes objects of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeClass {
    pub name: String,
    pub threading: Threading,
}

/// A library of an assembly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    /// Where the library lies instead of next to the manifest.
    pub load_from: Option<String>,
    pub classes: Vec<WindowClass>,
    pub runtime_classes: Vec<RuntimeClass>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Setting {
    pub(crate) namespace: String,
    pub(crate) name: String,
    pub(crate) value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dependency {
    pub(crate) identity: Identity,
    pub(crate) is_optional: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Compatibility {
    pub(crate) systems: Vec<[u8; 16]>,
    pub(crate) max_version_tested: u64,
}

/// The newest Windows a program says it was tested on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tested {
    /// Major and minor number of the newest one it names.
    pub system: Option<(u16, u16)>,
    /// The highest full version, with 16 bits for each of its parts, or 0.
    pub highest: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Privileges {
    pub(crate) level: u32,
    pub(crate) has_ui_access: bool,
}

/// What a program or a library says about itself and what it needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub identity: Identity,
    pub files: Vec<File>,
    pub(crate) dependencies: Vec<Dependency>,
    pub(crate) settings: Vec<Setting>,
    pub(crate) compatibility: Compatibility,
    pub(crate) privileges: Privileges,
}

impl Manifest {
    /// Reads the text of a manifest, as tolerantly as Windows does.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim_start_matches('\u{feff}').trim_end_matches('\0');
        let root = rikka_xml::parse_lenient(text).ok_or(Error::NoAssembly)?;
        if root.name() != "assembly" {
            return Err(Error::NoAssembly);
        }
        let mut manifest = Self::default();
        for child in root.children() {
            match child.name() {
                "assemblyIdentity" => manifest.identity = Identity::read(child)?,
                "file" => manifest.files.extend(read_file(child)),
                "dependency" => {
                    let is_optional = child
                        .attribute("optional")
                        .is_some_and(|optional| optional.eq_ignore_ascii_case("yes"));
                    for identity in child
                        .children_named("dependentAssembly")
                        .flat_map(|assembly| assembly.children_named("assemblyIdentity"))
                    {
                        manifest.dependencies.push(Dependency {
                            identity: Identity::read(identity)?,
                            is_optional,
                        });
                    }
                }
                "application" => manifest.settings.extend(
                    child
                        .children_named("windowsSettings")
                        .flat_map(Element::children)
                        .map(read_setting),
                ),
                "compatibility" => read_compatibility(child, &mut manifest.compatibility),
                "trustInfo" => {
                    let level = child
                        .descendants()
                        .find(|element| element.name() == "requestedExecutionLevel");
                    manifest.privileges = level.map(read_privileges).unwrap_or_default();
                }
                _ => {}
            }
        }
        Ok(manifest)
    }
}

fn read_file(element: &Element<'_>) -> Option<File> {
    Some(File {
        name: element.attribute("name")?.to_owned(),
        load_from: element.attribute("loadFrom").map(str::to_owned),
        classes: element
            .children_named("windowClass")
            .map(|class| WindowClass {
                name: class.text().into_owned(),
                is_versioned: class
                    .attribute("versioned")
                    .is_none_or(|versioned| !versioned.eq_ignore_ascii_case("no")),
            })
            .collect(),
        runtime_classes: element
            .children_named("activatableClass")
            .filter_map(read_runtime_class)
            .collect(),
    })
}

fn read_runtime_class(element: &Element<'_>) -> Option<RuntimeClass> {
    let threading = match element.attribute("threadingModel") {
        Some(model) if model.eq_ignore_ascii_case("sta") => Threading::SingleThreaded,
        Some(model) if model.eq_ignore_ascii_case("mta") => Threading::MultiThreaded,
        _ => Threading::Any,
    };
    Some(RuntimeClass {
        name: element.attribute("name")?.to_owned(),
        threading,
    })
}

fn read_setting(element: &Element<'_>) -> Setting {
    Setting {
        namespace: element.namespace().unwrap_or_default().to_owned(),
        name: element.name().to_owned(),
        value: element.text().into_owned(),
    }
}

impl Manifest {
    /// The newest Windows the program behind this was tested on.
    #[must_use]
    pub fn tested(&self) -> Tested {
        const SYSTEMS: [(&str, (u16, u16)); 5] = [
            ("e2011457-1546-43c5-a5fe-008deee3d3f0", (6, 0)),
            ("35138b9a-5d96-4fbd-8e2d-a2440225f93a", (6, 1)),
            ("4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38", (6, 2)),
            ("1f676c76-80e1-4239-95bb-83d0f6d0da78", (6, 3)),
            ("8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a", (10, 0)),
        ];
        let is_named = |identifier: &str| {
            let identifier = read_identifier(identifier);
            identifier.is_some_and(|identifier| self.compatibility.systems.contains(&identifier))
        };
        Tested {
            system: SYSTEMS
                .iter()
                .rev()
                .find(|(identifier, _)| is_named(identifier))
                .map(|(_, version)| *version),
            highest: self.compatibility.max_version_tested,
        }
    }
}

fn read_compatibility(element: &Element<'_>, compatibility: &mut Compatibility) {
    for element in element.descendants() {
        match element.name() {
            "supportedOS" => compatibility
                .systems
                .extend(element.attribute("Id").and_then(read_identifier)),
            "maxversiontested" => {
                let version = element
                    .attribute("Id")
                    .and_then(|version| version.parse::<crate::Version>().ok());
                let packed = version.unwrap_or_default().0;
                compatibility.max_version_tested = packed
                    .iter()
                    .fold(0, |packed, part| packed << 16 | u64::from(*part));
            }
            _ => {}
        }
    }
}

fn read_identifier(text: &str) -> Option<[u8; 16]> {
    let digits: String = text
        .chars()
        .filter(|letter| !matches!(letter, '{' | '}' | '-'))
        .collect();
    let number = u128::from_str_radix(&digits, 16).ok()?;
    let mut bytes = number.to_be_bytes();
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    (digits.len() == 32).then_some(bytes)
}

fn read_privileges(element: &Element<'_>) -> Privileges {
    let level = match element.attribute("level") {
        Some(level) if level.eq_ignore_ascii_case("highestAvailable") => 2,
        Some(level) if level.eq_ignore_ascii_case("requireAdministrator") => 3,
        Some(_) => 1,
        None => 0,
    };
    Privileges {
        level,
        has_ui_access: element
            .attribute("uiAccess")
            .is_some_and(|access| access.eq_ignore_ascii_case("true")),
    }
}
