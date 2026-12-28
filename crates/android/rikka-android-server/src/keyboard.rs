use std::path::Path;

use rikka_android_keyboard::{KeyCharacterMap, Layout};

use crate::Result;

const GENERIC: &str = "system/usr/keychars/Generic.kcm";

/// What the keys of the person type.
#[derive(Debug)]
pub(crate) struct Keyboard {
    generic: KeyCharacterMap,
    layout: Option<Layout>,
    group: u32,
    pub(crate) characters: KeyCharacterMap,
    /// How often that has changed.
    pub(crate) generation: i32,
}

impl Keyboard {
    pub(crate) fn load(android: &Path) -> Result<Self> {
        let generic = KeyCharacterMap::parse(&std::fs::read_to_string(android.join(GENERIC))?)?;
        Ok(Self {
            characters: generic.clone(),
            generic,
            layout: None,
            group: 0,
            generation: 1,
        })
    }

    pub(crate) fn follow(&mut self, layout: Layout) {
        self.layout = Some(layout);
        self.type_anew();
    }

    /// Changes which of its layouts the keyboard types in, and tells whether
    /// that is another one than before.
    pub(crate) fn switch(&mut self, group: u32) -> bool {
        let is_other = self.group != group;
        if is_other {
            self.group = group;
            self.type_anew();
        }
        is_other
    }

    fn type_anew(&mut self) {
        let mut characters = self.generic.clone();
        if let Some(layout) = &self.layout {
            characters.follow(layout, self.group);
        }
        self.characters = characters;
        self.generation += 1;
    }
}
