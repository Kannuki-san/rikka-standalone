use std::fs;
use std::path::{Path, PathBuf};

use rikka_android_package::AppFiles;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use tempfile::TempDir;

use crate::packages::{BASE, Examined, PACKAGE_KIND, split_file};
use crate::{Device, Result, System};

const APP: &str = "app";

#[derive(Debug)]
pub(crate) struct Draft {
    folder: TempDir,
    pub(crate) examined: Examined,
}

impl Draft {
    fn new(folder: TempDir, files: &[PathBuf], device: &Device) -> Result<Self> {
        let app = folder.path().join(APP);
        fs::create_dir(&app)?;
        let mut copies = Vec::new();
        for (index, file) in files.iter().enumerate() {
            let copy = app.join(format!("{index}.{PACKAGE_KIND}"));
            fs::copy(file, &copy)?;
            copies.push(copy);
        }
        let mut examined = Examined::of(&copies, device)?;
        examined.extract_libraries(&app)?;
        name_files(&examined.files, &app)?;
        for unused in copies.iter().filter(|copy| copy.exists()) {
            fs::remove_file(unused)?;
        }
        Ok(Self { folder, examined })
    }

    pub(crate) fn package(&self) -> &str {
        &self.examined.files.manifest().package
    }

    pub(crate) fn put_into(&self, place: &Path) -> Result<()> {
        let app = self.folder.path().join(APP);
        match renameat_with(CWD, &app, CWD, place, RenameFlags::EXCHANGE) {
            Err(Errno::NOENT) => fs::rename(&app, place)?,
            swapped => swapped.map_err(std::io::Error::from)?,
        }
        Ok(())
    }
}

fn name_files(files: &AppFiles, folder: &Path) -> Result<()> {
    for (split, file) in files.files() {
        let name = split.map_or_else(|| BASE.to_owned(), split_file);
        fs::rename(file, folder.join(name))?;
    }
    Ok(())
}

impl System {
    pub(crate) fn draft(&self, files: &[PathBuf]) -> Result<Draft> {
        let device = self.device.lock().clone();
        Draft::new(self.work_folder()?, files, &device)
    }
}
