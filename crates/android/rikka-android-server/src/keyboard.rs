use std::path::Path;

use rikka_android_keyboard::{KeyCharacterMap, Layout, Meaning, Modifiers, key_code};

use crate::Result;

const GENERIC: &str = "system/usr/keychars/Generic.kcm";

/// What the keys of the person type.
#[derive(Debug)]
pub(crate) struct Keyboard {
    generic: KeyCharacterMap,
    layout: Option<Layout>,
    /// The layout a program types with at the moment, which apps do not know.
    made_up: Option<Layout>,
    group: u32,
    pub(crate) characters: KeyCharacterMap,
    /// How often that has changed.
    pub(crate) generation: i32,
}

/// What a press tells an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stroke {
    /// A key, with the keys that have to be held for it.
    Key(i32, Modifiers),
    /// A character none of its keys types.
    Character(char),
}

impl Keyboard {
    pub(crate) fn load(android: &Path) -> Result<Self> {
        let generic = KeyCharacterMap::parse(&std::fs::read_to_string(android.join(GENERIC))?)?;
        Ok(Self {
            characters: generic.clone(),
            generic,
            layout: None,
            made_up: None,
            group: 0,
            generation: 1,
        })
    }

    /// Types with a layout from now on, and tells whether apps have to know.
    pub(crate) fn follow(&mut self, layout: Layout) -> bool {
        if layout.is_made_up() {
            self.made_up = Some(layout);
            return false;
        }
        self.made_up = None;
        let is_other = self.layout.as_ref() != Some(&layout);
        if is_other {
            self.layout = Some(layout);
            self.type_anew();
        }
        is_other
    }

    /// Changes which of its layouts the keyboard types in, and tells whether
    /// apps have to know.
    pub(crate) fn switch(&mut self, group: u32) -> bool {
        let is_other = self.made_up.is_none() && self.group != group;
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

    /// What a press of a key of Linux tells an app.
    pub(crate) fn stroke(&self, key: u32) -> Option<Stroke> {
        let none = Modifiers::default();
        let Some(made_up) = &self.made_up else {
            return Some(Stroke::Key(self.code(key)?, none));
        };
        Some(match made_up.meaning(key, 0)? {
            Meaning::Key(code) => Stroke::Key(code, none),
            Meaning::Character(character) => match self.characters.key_for(character) {
                Some((code, modifiers)) => Stroke::Key(code, modifiers),
                None => Stroke::Character(character),
            },
        })
    }

    /// The number Android has for a key of the person's keyboard.
    pub(crate) fn code(&self, key: u32) -> Option<i32> {
        let laid = self.layout.as_ref();
        laid.and_then(|layout| layout.code(key, self.group))
            .or_else(|| key_code(key))
    }
}
