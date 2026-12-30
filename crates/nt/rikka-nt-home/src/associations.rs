use std::collections::BTreeSet;

use crate::command::{split_arguments, split_command};
use crate::registry::Registry;

const MACHINE: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes";
const PERSON: &str = "Software\\Classes";
const PERSON_CLASSES: &str = "_Classes";
const URL_PROTOCOL: &str = "URL Protocol";
const OF_DESKTOP: [&str; 5] = ["file", "ftp", "http", "https", "mailto"];

/// A kind of file a program opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Association {
    /// What names of such files end with, without the dot.
    pub extension: String,
    /// The program, as Windows names it.
    pub executable: String,
}

fn is_of_desktop(scheme: &str) -> bool {
    OF_DESKTOP
        .iter()
        .any(|known| known.eq_ignore_ascii_case(scheme))
}

fn is_scheme(name: &str) -> bool {
    let is_allowed =
        |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '+' | '-' | '.');
    name.starts_with(|first: char| first.is_ascii_alphabetic()) && name.chars().all(is_allowed)
}

impl Registry {
    fn class_roots(&self) -> Vec<String> {
        self.person()
            .iter()
            .flat_map(|person| {
                [
                    format!("{person}{PERSON_CLASSES}"),
                    format!("{person}\\{PERSON}"),
                ]
            })
            .chain([MACHINE.to_owned()])
            .collect()
    }

    fn open_command(&self, class: &str) -> Option<(String, String)> {
        let command = self
            .class_roots()
            .iter()
            .find_map(|root| self.text(&format!("{root}\\{class}\\shell\\open\\command"), ""))?;
        Some(split_command(&command)).filter(|(program, _)| !program.is_empty())
    }

    /// Which kinds of files programs said they open since they were installed.
    #[must_use]
    pub fn associations(&self) -> Vec<Association> {
        let mut associations: Vec<Association> = Vec::new();
        for root in self.class_roots() {
            for name in self.changed_below(&root) {
                let Some(extension) = name.strip_prefix('.') else {
                    continue;
                };
                let path = format!("{root}\\{name}");
                let main = self.text(&path, "");
                let others = self.values(&format!("{path}\\OpenWithProgids"));
                let classes = main
                    .into_iter()
                    .chain(others.into_iter().map(|(name, _)| name));
                for (executable, _) in classes.filter_map(|class| self.open_command(&class)) {
                    let association = Association {
                        extension: extension.to_ascii_lowercase(),
                        executable,
                    };
                    if !associations.contains(&association) {
                        associations.push(association);
                    }
                }
            }
        }
        associations
    }

    /// The schemes of addresses programs said they open since they were
    /// installed, without those that belong to the desktop.
    #[must_use]
    pub fn schemes(&self) -> Vec<String> {
        let mut schemes = BTreeSet::new();
        for root in self.class_roots() {
            for name in self.changed_below(&root) {
                let is_offered = is_scheme(&name)
                    && !is_of_desktop(&name)
                    && self
                        .value(&format!("{root}\\{name}"), URL_PROTOCOL)
                        .is_some()
                    && self.open_command(&name).is_some();
                if is_offered {
                    schemes.insert(name.to_ascii_lowercase());
                }
            }
        }
        schemes.into_iter().collect()
    }

    pub(crate) fn program_behind(&self, address: &str) -> Option<String> {
        let (scheme, _) = address.split_once(':')?;
        let (program, _) = self.opener(address).filter(|_| !is_of_desktop(scheme))?;
        Some(program)
    }

    /// The program that opens `address`, and what it is started with.
    #[must_use]
    pub fn opener(&self, address: &str) -> Option<(String, Vec<String>)> {
        const PLACES: [&str; 3] = ["%1", "%L", "%l"];
        let (scheme, _) = address.split_once(':')?;
        if !is_scheme(scheme) {
            return None;
        }
        let (program, arguments) = self.open_command(scheme)?;
        let filled = split_arguments(&arguments).into_iter().map(|argument| {
            match PLACES.iter().find(|place| argument.contains(**place)) {
                Some(place) => argument.replace(place, address),
                None => argument,
            }
        });
        Some((program, filled.collect()))
    }
}
