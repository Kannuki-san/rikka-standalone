use rikka_nix::{Distribution, Document, Module};

use crate::error::Result;
use crate::kept_file::KeptFile;
use crate::site::Site;

pub(crate) fn drop_unoffered(site: &Site) -> Result<()> {
    let distribution = Distribution::read(&site.catalog)?;
    let file = KeptFile::open(&site.modules, Module::Apps.file_name())?;
    let Some(original) = file.original() else {
        return Ok(());
    };

    let mut apps = Document::parse(original).map_err(rikka_nix::Error::from)?;
    distribution.drop_unoffered(&mut apps)?;
    match apps.source() == original {
        true => Ok(()),
        false => file.write(apps.source()),
    }
}
