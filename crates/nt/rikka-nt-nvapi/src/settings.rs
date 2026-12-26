use crate::status::{Answer, Status};
use crate::structures::{Application, Profile, Setting, text_of, wide_text};

const BASE_NAME: &str = "Base Profile";
pub(crate) const BASE: u32 = 1;

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    number: u32,
    name: String,
    support: u32,
    settings: Vec<Box<Setting>>,
    applications: Vec<Box<Application>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Profiles {
    entries: Vec<Entry>,
    next: u32,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            entries: vec![Entry::new(BASE, BASE_NAME.to_owned(), 1)],
            next: BASE + 1,
        }
    }
}

fn program(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.to_lowercase()
}

impl Entry {
    fn new(number: u32, name: String, support: u32) -> Self {
        Self {
            number,
            name,
            support,
            settings: Vec::new(),
            applications: Vec::new(),
        }
    }

    pub(crate) fn describe(&self, to: &mut Profile) {
        to.name = wide_text(&self.name);
        to.support = self.support;
        to.is_predefined = (self.number == BASE).into();
        to.application_count = self.applications.len() as u32;
        to.setting_count = self.settings.len() as u32;
    }

    pub(crate) fn settings(&self) -> &[Box<Setting>] {
        &self.settings
    }

    pub(crate) fn applications(&self) -> &[Box<Application>] {
        &self.applications
    }

    pub(crate) fn setting(&self, id: u32) -> Option<&Setting> {
        let mut settings = self.settings.iter();
        settings
            .find(|setting| setting.id == id)
            .map(|setting| &**setting)
    }

    pub(crate) fn set(&mut self, setting: Box<Setting>) {
        let mut settings = self.settings.iter_mut();
        match settings.find(|known| known.id == setting.id) {
            Some(known) => *known = setting,
            None => self.settings.push(setting),
        }
    }

    pub(crate) fn remove_setting(&mut self, id: u32) -> Answer {
        let known = self.settings.iter().position(|setting| setting.id == id);
        self.settings.remove(known.ok_or(Status::SettingNotFound)?);
        Ok(())
    }

    pub(crate) fn clear_settings(&mut self) {
        self.settings.clear();
    }

    pub(crate) fn application(&self, path: &str) -> Option<&Application> {
        let wanted = program(path);
        let mut applications = self.applications.iter();
        applications
            .find(|known| program(&text_of(&known.name)) == wanted)
            .map(|known| &**known)
    }

    pub(crate) fn remove_application(&mut self, path: &str) -> Answer {
        let wanted = program(path);
        let mut names = self.applications.iter().map(|known| text_of(&known.name));
        let known = names.position(|name| program(&name) == wanted);
        self.applications
            .remove(known.ok_or(Status::ExecutableNotFound)?);
        Ok(())
    }
}

impl Profiles {
    pub(crate) fn numbers(&self) -> impl ExactSizeIterator<Item = u32> {
        self.entries.iter().map(|entry| entry.number)
    }

    pub(crate) fn get(&self, number: u32) -> Result<&Entry, Status> {
        let mut entries = self.entries.iter();
        entries
            .find(|entry| entry.number == number)
            .ok_or(Status::ProfileNotFound)
    }

    pub(crate) fn get_mut(&mut self, number: u32) -> Result<&mut Entry, Status> {
        let mut entries = self.entries.iter_mut();
        entries
            .find(|entry| entry.number == number)
            .ok_or(Status::ProfileNotFound)
    }

    pub(crate) fn named(&self, name: &str) -> Result<u32, Status> {
        let mut entries = self.entries.iter();
        entries
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .map(|entry| entry.number)
            .ok_or(Status::ProfileNotFound)
    }

    pub(crate) fn create(&mut self, profile: &Profile) -> Result<u32, Status> {
        let name = text_of(&profile.name);
        if name.is_empty() {
            return Err(Status::ProfileNameEmpty);
        }
        if self.named(&name).is_ok() {
            return Err(Status::ProfileNameInUse);
        }
        let number = self.next;
        self.next += 1;
        self.entries.push(Entry::new(number, name, profile.support));
        Ok(number)
    }

    pub(crate) fn remove(&mut self, number: u32) -> Answer {
        self.get(number)?;
        if number == BASE {
            return Err(Status::InvalidArgument);
        }
        self.entries.retain(|entry| entry.number != number);
        Ok(())
    }

    pub(crate) fn of_program(&self, path: &str) -> Result<(u32, &Application), Status> {
        let mut entries = self.entries.iter();
        entries
            .find_map(|entry| Some((entry.number, entry.application(path)?)))
            .ok_or(Status::ExecutableNotFound)
    }

    pub(crate) fn add_application(&mut self, number: u32, application: Box<Application>) -> Answer {
        self.get(number)?;
        if self.of_program(&text_of(&application.name)).is_ok() {
            return Err(Status::ExecutableAlreadyInUse);
        }
        self.get_mut(number)?.applications.push(application);
        Ok(())
    }
}
