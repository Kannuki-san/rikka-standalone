use browser_model::{FolderId, ProfileId, SpaceId};
use rikka_app::prelude::*;

use crate::menus::{profile_name, space_name};
use crate::shell::Shell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deleting {
    Profile(ProfileId),
    Space(SpaceId),
    Folder(FolderId),
}

impl Deleting {
    fn title(self, shell: &Shell) -> Option<Label> {
        let model = shell.model();
        Some(match self {
            Deleting::Profile(id) => {
                let profile = model.profiles.list().iter().find(|known| known.id == id)?;
                tr!(
                    "browser.deleting.profile",
                    name = profile_name(&profile.name).as_str()
                )
            }
            Deleting::Space(id) => tr!(
                "browser.deleting.space",
                name = space_name(&model.spaces.get(id)?.name).as_str()
            ),
            Deleting::Folder(id) => tr!(
                "browser.deleting.folder",
                name = model.pinned.folder(id)?.name.as_str()
            ),
        })
    }

    fn detail(self) -> Label {
        match self {
            Deleting::Profile(_) => tr!("browser.deleting.profile-detail"),
            Deleting::Space(_) => tr!("browser.deleting.space-detail"),
            Deleting::Folder(_) => tr!("browser.deleting.folder-detail"),
        }
    }

    pub(super) fn prompt(self, shell: &Shell) -> Option<Sheet> {
        Some(confirm_prompt(
            self.title(shell)?,
            self.detail(),
            tr!("browser.deleting.delete"),
            Shell::answer_deleting,
        ))
    }
}

impl Shell {
    pub(crate) fn ask_to_delete(&mut self, deleting: Deleting) {
        self.deleting.set(Some(deleting));
    }

    fn answer_deleting(&mut self, deletes: bool) {
        let Some(deleting) = self.deleting.take().filter(|_| deletes) else {
            return;
        };
        match deleting {
            Deleting::Profile(profile) => self.delete_profile(profile),
            Deleting::Space(space) => self.delete_space(space),
            Deleting::Folder(folder) => self.delete_folder(folder),
        }
    }
}
