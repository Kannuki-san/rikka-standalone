use std::collections::HashMap;

const FIRST: u16 = 0xc000;

pub(crate) const SYSTEM_CLASSES: [&str; 24] = [
    "Button",
    "Edit",
    "Static",
    "ListBox",
    "ScrollBar",
    "ComboBox",
    "MDIClient",
    "ComboLBox",
    "DDEMLEvent",
    "DDEMLMom",
    "",
    "DDEMLAnsiClient",
    "DDEMLUnicodeClient",
    "DDEMLAnsiServer",
    "DDEMLUnicodeServer",
    "IME",
    "Ghost",
    "#32769",
    "#32770",
    "#32768",
    "UMenu",
    "#32771",
    "#32772",
    "#32773",
];

#[derive(Debug, Default)]
pub(crate) struct Atoms {
    names: Vec<String>,
    by_name: HashMap<String, u16>,
}

fn folded(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

impl Atoms {
    pub(crate) fn add(&mut self, name: &str) -> u16 {
        if let Some(number) = name.strip_prefix('#').and_then(|name| name.parse().ok()) {
            return number;
        }
        if let Some(found) = self.find(name) {
            return found;
        }
        let atom = FIRST + self.names.len() as u16;
        self.names.push(name.to_owned());
        self.by_name.insert(folded(name), atom);
        atom
    }

    pub(crate) fn find(&self, name: &str) -> Option<u16> {
        self.by_name.get(&folded(name)).copied()
    }

    pub(crate) fn text(&self, atom: u16) -> String {
        atom.checked_sub(FIRST)
            .and_then(|index| self.names.get(usize::from(index)).cloned())
            .unwrap_or_else(|| format!("#{atom}"))
    }
}
