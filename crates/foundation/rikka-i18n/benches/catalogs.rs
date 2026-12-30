use std::path::PathBuf;

use rikka_i18n::I18n;
use rikka_test_bench::{Arguments, in_fresh_processes};

const SAMPLES: usize = 7;
const ROUNDS: usize = 20;
const CATALOGS: &str = "../../../apps/system/settings/locales";
const LOCALES: [&str; 2] = ["en", "ja"];

fn main() {
    let arguments = Arguments::read();
    let folder = PathBuf::from(arguments.words().next().unwrap_or(CATALOGS));
    let mut catalogs: Vec<(&'static str, &'static str)> = std::fs::read_dir(&folder)
        .expect("a locales folder")
        .map(|entry| {
            let path = entry.expect("a catalog").path();
            let name = path
                .file_name()
                .expect("a catalog file name")
                .to_string_lossy()
                .into_owned();
            let source = std::fs::read_to_string(&path).expect("a readable catalog");
            (&*name.leak(), &*source.leak())
        })
        .collect();
    catalogs.sort_unstable();
    let catalogs: &'static [(&'static str, &'static str)] = catalogs.leak();
    let bytes: usize = catalogs.iter().map(|(_, source)| source.len()).sum();
    in_fresh_processes(
        &format!("i18n: {} catalogs, {bytes} bytes", catalogs.len()),
        SAMPLES,
        |sample| {
            for locale in LOCALES {
                sample.repeat(format!("build, negotiated {locale}"), ROUNDS, || {
                    I18n::builder()
                        .embedded(catalogs)
                        .locale(locale)
                        .build()
                        .expect("valid catalogs")
                });
            }
        },
    );
}
