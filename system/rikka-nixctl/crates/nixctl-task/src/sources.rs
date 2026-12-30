use std::process::Command;

use rikka_nix::{Document, FlakeMetadata, FlakeRef, Module, Sources, cache_options};

use crate::command::{self, Stream};
use crate::error::Result;
use crate::kept_file::KeptFile;
use crate::site::Site;
use crate::task::{LOG_FORMAT, Report, program, succeeded};

pub(crate) fn open(site: &Site) -> Result<KeptFile> {
    KeptFile::open(&site.modules, Module::Sources.file_name())
}

pub(crate) fn follow(file: &KeptFile, site: &Site, report: &mut dyn Report) -> Result<()> {
    let mut sources = read(file)?;
    let before = sources.clone();
    for (name, source) in sources.iter_mut() {
        let Some(flake) = source.flake.as_mut().filter(|flake| !flake.held) else {
            continue;
        };
        match newest(&flake.reference, file, site, report) {
            Ok(newest) => flake.locked = newest.locked,
            Err(error) => report.output(&format!("{name} stays at its current revision: {error}")),
        }
    }
    if sources == before {
        return Ok(());
    }
    let document = sources.document().map_err(rikka_nix::Error::from)?;
    file.write(document.source())
}

pub(crate) fn trust_caches(command: &mut Command, site: &Site) -> Result<()> {
    command.args(cache_options(&read(&open(site)?)?.caches()));
    Ok(())
}

fn read(file: &KeptFile) -> Result<Sources> {
    let Some(source) = file.original() else {
        return Ok(Sources::default());
    };
    let document = Document::parse(source).map_err(rikka_nix::Error::from)?;
    Ok(Sources::read(&document).map_err(rikka_nix::Error::from)?)
}

fn newest(
    reference: &FlakeRef,
    file: &KeptFile,
    site: &Site,
    report: &mut dyn Report,
) -> Result<FlakeMetadata> {
    let mut command = program(site, "nix");
    command
        .args(["flake", "metadata", "--json", "--refresh"])
        .arg("--no-write-lock-file")
        .arg(reference.as_str())
        .args(LOG_FORMAT);
    file.owner().run_as(&mut command)?;
    let mut answer = String::new();
    let status = command::run(command, &mut |stream, line| match stream {
        Stream::Stdout => answer.push_str(line),
        Stream::Stderr => report.output(line),
    })?;
    succeeded("nix", status)?;
    Ok(FlakeMetadata::read(answer.as_bytes()).map_err(rikka_nix::Error::from)?)
}
