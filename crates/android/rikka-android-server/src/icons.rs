use std::path::PathBuf;

use crate::System;

const FOLDER: &str = "system/icons";

impl System {
    /// The picture of an app, if one has been drawn.
    pub(crate) fn icon_file(&self, package: &str) -> Option<PathBuf> {
        let file = self.place.data.join(FOLDER).join(format!("{package}.png"));
        file.exists().then_some(file)
    }
}
