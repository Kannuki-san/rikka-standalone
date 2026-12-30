use std::hint::black_box;
use std::process::ExitCode;

use bench_report::{Mode, Suite};
use rikka_text_unicode::{Bidi, TextAnalysis};
use text_unicode::{
    icu_graphemes, icu_lines, icu_nfc, icu_nfd, icu_words, rikka_bidi, rikka_graphemes,
    rikka_lines, rikka_nfc, rikka_nfd, rikka_words, unicode_cases, unicode_rs_bidi,
    unicode_rs_graphemes, unicode_rs_lines, unicode_rs_nfc, unicode_rs_nfd, unicode_rs_words,
};

type Run = fn(&str) -> usize;

struct Operation {
    name: &'static str,
    engines: [(&'static str, Run); 3],
}

const OPERATIONS: [Operation; 5] = [
    Operation {
        name: "graphemes",
        engines: [
            ("rikka", |text| rikka_graphemes(text).len()),
            ("icu4x", |text| icu_graphemes(text).len()),
            ("unicode-rs", |text| unicode_rs_graphemes(text).len()),
        ],
    },
    Operation {
        name: "words",
        engines: [
            ("rikka", |text| rikka_words(text).len()),
            ("icu4x", |text| icu_words(text).len()),
            ("unicode-rs", |text| unicode_rs_words(text).len()),
        ],
    },
    Operation {
        name: "line-breaks",
        engines: [
            ("rikka", |text| rikka_lines(text).len()),
            ("icu4x", |text| icu_lines(text).len()),
            ("unicode-rs", |text| unicode_rs_lines(text).len()),
        ],
    },
    Operation {
        name: "nfc",
        engines: [
            ("rikka", |text| rikka_nfc(text).len()),
            ("icu4x", |text| icu_nfc(text).len()),
            ("unicode-rs", |text| unicode_rs_nfc(text).len()),
        ],
    },
    Operation {
        name: "nfd",
        engines: [
            ("rikka", |text| rikka_nfd(text).len()),
            ("icu4x", |text| icu_nfd(text).len()),
            ("unicode-rs", |text| unicode_rs_nfd(text).len()),
        ],
    },
];

fn main() -> ExitCode {
    Suite::run("text-unicode", |suite| {
        for sample in unicode_cases() {
            let text = sample.text.as_str();
            for operation in &OPERATIONS {
                suite.compare(
                    &format!("{}/{}", operation.name, sample.name),
                    Mode::Repeated,
                    |case| {
                        for (engine, run) in operation.engines {
                            case.engine(engine, |bencher| bencher.iter(|| run(black_box(text))))?;
                        }
                        Ok(())
                    },
                )?;
            }
            suite.compare(&format!("bidi/{}", sample.name), Mode::Repeated, |case| {
                let mut bidi = Bidi::new();
                let mut analysis = TextAnalysis::new();
                case.engine("rikka", |bencher| {
                    bencher.iter(|| rikka_bidi(&mut bidi, &mut analysis, black_box(text)));
                })?;
                case.engine("unicode-rs", |bencher| {
                    bencher.iter(|| unicode_rs_bidi(black_box(text)));
                })
            })?;
        }
        Ok(())
    })
}
