use rikka_nt_com::{Factory, Guid, HResult, Outcome, class_object, status_of};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Library, LibraryFunction, RegistryRoot, RegistryValue, User, ValueData,
};

use crate::codec::{CLASSES, Class, PICTURE_FILTER, SOUND_FILTER};
use crate::keys::{VIDEO, lettered, numbered};
use crate::media::PLATFORM;
use crate::registration::filter_data;
use crate::{show, transform};

pub(crate) const NAME: &str = "msmpeg2vdec.dll";

/// What Windows programs load to decode films and their sound.
#[must_use]
pub fn media_library() -> Library {
    let functions = function_table! {
        DllCanUnloadNow => stays,
        DllGetClassObject => class_of,
        DllRegisterServer => registered,
        DllUnregisterServer => registered,
    };
    let exports = functions
        .iter()
        .zip(1..)
        .map(|(function, ordinal)| LibraryFunction {
            name: Some(function.name),
            ordinal,
            function: *function,
        });
    Library {
        name: NAME,
        exports: exports.collect(),
        imports: vec![PLATFORM, show::COM, show::FILES],
        version: None,
    }
}

fn stays() -> u32 {
    HResult::FALSE.0
}

fn registered() -> u32 {
    HResult::OK.0
}

fn transform<const CLASS: usize>(id: &Guid, to: User<u64>) -> Outcome {
    transform::make(&CLASSES[CLASS], id, to)
}

const FACTORIES: [Factory; CLASSES.len()] = [
    transform::<0>,
    transform::<1>,
    transform::<2>,
    transform::<3>,
    transform::<4>,
    transform::<5>,
    transform::<6>,
];

pub(crate) const SOURCE_CLASS: &str = "7d3c9a52-1f64-4e0b-8c35-a9e21b6f4d08";

const READ_BY_SOURCE: [&str; 4] = ["mp4", "m4v", "m4a", "mov"];

const FILTERS: [(&str, Factory); 3] = [
    (PICTURE_FILTER.id, |id, to| {
        show::make_decoder(&PICTURE_FILTER, id, to)
    }),
    (SOUND_FILTER.id, |id, to| {
        show::make_decoder(&SOUND_FILTER, id, to)
    }),
    (SOURCE_CLASS, show::make_source),
];

fn class_of(class: User<Guid>, id: User<Guid>, to: User<u64>) -> u32 {
    let done = || {
        let wanted = class.read()?;
        let ids = CLASSES.iter().map(|class| class.id);
        let mut transforms = ids.zip(FACTORIES);
        let mut filters = FILTERS.into_iter();
        let is_wanted = |(id, _): &(&str, Factory)| Guid::new(id) == wanted;
        let (_, factory) = transforms
            .find(is_wanted)
            .or_else(|| filters.find(is_wanted))
            .ok_or(HResult::CLASS_NOT_AVAILABLE)?;
        class_object(factory, &id.read()?, to)
    };
    status_of(done())
}

/// Registers the classes, for programs of 64 and of 32 bits.
#[must_use]
pub fn media_values() -> Vec<RegistryValue> {
    const ROOTS: [&str; 2] = ["SOFTWARE\\Classes", "SOFTWARE\\Classes\\WOW6432Node"];
    let of_class = |root: &'static str| CLASSES.iter().flat_map(move |class| values(root, class));
    let of_filters = |root: &'static str| {
        let filters = FILTERS.into_iter();
        filters.flat_map(move |(id, _)| server(root, id))
    };
    let of_types = |root: &'static str| {
        [&PICTURE_FILTER, &SOUND_FILTER]
            .into_iter()
            .map(move |class| filter_types(root, class))
    };
    let of_files = |root: &'static str| {
        READ_BY_SOURCE.into_iter().map(move |ending| {
            let key = format!("{root}\\Media Type\\Extensions\\.{ending}");
            value(&key, "Source Filter", text(&format!("{{{SOURCE_CLASS}}}")))
        })
    };
    ROOTS
        .into_iter()
        .flat_map(|root| {
            of_class(root)
                .chain(of_filters(root))
                .chain(of_types(root))
                .chain(of_files(root))
        })
        .collect()
}

fn value(key: &str, name: &'static str, data: ValueData) -> RegistryValue {
    RegistryValue {
        root: RegistryRoot::Machine,
        key: key.to_owned(),
        name,
        data,
    }
}

fn text(text: &str) -> ValueData {
    ValueData::Text(text.to_owned())
}

fn server(root: &str, id: &str) -> Vec<RegistryValue> {
    let id = id.to_uppercase();
    let server = format!("{root}\\CLSID\\{{{id}}}\\InprocServer32");
    vec![
        value(&server, "", text(&format!("C:\\Windows\\System32\\{NAME}"))),
        value(&server, "ThreadingModel", text("Both")),
    ]
}

fn filter_types(root: &str, class: &Class) -> RegistryValue {
    const FILTERS: &str = "{083863F1-70DE-11D0-BD40-00A0C911CE86}";
    const MERIT: u32 = 0x5f_ffff;
    const PCM: u32 = 1;
    let major = class.major_type();
    let pairs = |subtypes: Vec<Guid>| subtypes.into_iter().map(|subtype| (major, subtype));
    let input = class.accepted.iter().map(|accepted| accepted.subtype);
    let output = if class.is_for_sound() {
        vec![numbered(PCM)]
    } else {
        [b"NV12", b"YV12", b"YUY2"].map(lettered).to_vec()
    };
    let input: Vec<_> = pairs(input.collect()).collect();
    let output: Vec<_> = pairs(output).collect();
    let id = class.id.to_uppercase();
    let key = format!("{root}\\CLSID\\{FILTERS}\\Instance\\{{{id}}}");
    let data = filter_data(MERIT, &input, &output);
    value(&key, "FilterData", ValueData::Bytes(data))
}

fn values(root: &str, class: &Class) -> Vec<RegistryValue> {
    let mut values = server(root, class.id);
    if class.is_registered {
        return values;
    }
    const DECODERS: &str = "d6c02d4b-6833-45b4-971a-05a4b04bab91";
    let transforms = format!("{root}\\MediaFoundation\\Transforms");
    let transform = format!("{transforms}\\{}", class.id);
    let inputs = class.accepted.iter().map(|accepted| accepted.subtype);
    let outputs = [b"NV12", b"P010", b"YV12", b"IYUV", b"I420", b"YUY2"];
    values.extend([
        value(&transform, "", text(class.name)),
        value(&transform, "InputTypes", types(VIDEO, inputs)),
        value(
            &transform,
            "OutputTypes",
            types(VIDEO, outputs.into_iter().map(lettered)),
        ),
        value(
            &format!("{transforms}\\Categories\\{DECODERS}\\{}", class.id),
            "",
            text(""),
        ),
    ]);
    values
}

fn types(major: Guid, subtypes: impl Iterator<Item = Guid>) -> ValueData {
    ValueData::Bytes(
        subtypes
            .flat_map(|subtype| [major.0, subtype.0].concat())
            .collect(),
    )
}
