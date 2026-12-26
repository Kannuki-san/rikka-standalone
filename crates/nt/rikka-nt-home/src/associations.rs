use crate::command::split_command;
use crate::registry::Registry;

const MACHINE: &str = "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes";
const PERSON: &str = "Software\\Classes";
const PERSON_CLASSES: &str = "_Classes";

/// A kind of file a program opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Association {
    /// What names of such files end with, without the dot.
    pub extension: String,
    /// The program, as Windows names it.
    pub executable: String,
}

impl Registry {
    /// Which kinds of files programs said they open since they were installed.
    #[must_use]
    pub fn associations(&self) -> Vec<Association> {
        let person = self.person();
        let roots: Vec<String> = person
            .iter()
            .flat_map(|person| {
                [
                    format!("{person}{PERSON_CLASSES}"),
                    format!("{person}\\{PERSON}"),
                ]
            })
            .chain([MACHINE.to_owned()])
            .collect();
        let command = |class: &str| {
            let command = roots.iter().find_map(|root| {
                self.text(&format!("{root}\\{class}\\shell\\open\\command"), "")
            })?;
            Some(split_command(&command).0).filter(|program| !program.is_empty())
        };
        let mut associations: Vec<Association> = Vec::new();
        for root in &roots {
            for name in self.changed_below(root) {
                let Some(extension) = name.strip_prefix('.') else {
                    continue;
                };
                let path = format!("{root}\\{name}");
                let main = self.text(&path, "");
                let others = self.values(&format!("{path}\\OpenWithProgids"));
                let classes = main
                    .into_iter()
                    .chain(others.into_iter().map(|(name, _)| name));
                for executable in classes.filter_map(|class| command(&class)) {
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
}
