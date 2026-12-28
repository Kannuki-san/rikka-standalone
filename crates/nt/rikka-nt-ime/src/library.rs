use rikka_nt_com::{Guid, HResult, class_object, status_of};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Library, LibraryFunction, RegistryRoot, RegistryValue, User, ValueData,
};

use crate::names::{ABILITIES, KEYBOARDS, PROFILE, SERVICE};
use crate::service;

pub(crate) const NAME: &str = "rikkaime.dll";
pub(crate) const CREATE_CATEGORIES: &str = "TF_CreateCategoryMgr";
pub(crate) const TASK_FREE: &str = "CoTaskMemFree";
const COM: (&str, &[&str]) = ("combase.dll", &[TASK_FREE]);
const FRAMEWORK: (&str, &[&str]) = ("msctf.dll", &[CREATE_CATEGORIES]);
const TITLE: &str = "Rikka";
const BAR_IS_HIDDEN: u32 = 3;
const HAS_NO_INPUT_SERVICE: u32 = 1;

/// What Windows programs load to be written in by the input method.
#[must_use]
pub fn input_method_library() -> Library {
    let functions = function_table! {
        DllCanUnloadNow => stays,
        DllGetClassObject => class_of,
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
        imports: vec![FRAMEWORK, COM],
        version: None,
    }
}

fn stays() -> u32 {
    HResult::FALSE.0
}

fn class_of(class: User<Guid>, id: User<Guid>, to: User<u64>) -> u32 {
    let done = || {
        if class.read()? != Guid::new(SERVICE) {
            return Err(HResult::CLASS_NOT_AVAILABLE);
        }
        class_object(service::make, &id.read()?, to)
    };
    status_of(done())
}

fn braced(id: &str) -> String {
    format!("{{{}}}", id.to_uppercase())
}

/// Registers the text service and makes it the keyboard of the languages that
/// are written with one.
#[must_use]
pub fn input_method_values() -> Vec<RegistryValue> {
    const CLASSES: [&str; 2] = ["SOFTWARE\\Classes", "SOFTWARE\\Classes\\WOW6432Node"];
    let (service, profile, keyboards) = (braced(SERVICE), braced(PROFILE), braced(KEYBOARDS));
    let value = |root, key: String, name, data| RegistryValue {
        root,
        key,
        name,
        data,
    };
    let machine = |key, name, data| value(RegistryRoot::Machine, key, name, data);
    let person = |key, name, data| value(RegistryRoot::Person, key, name, data);
    let text = |text: &str| ValueData::Text(text.to_owned());
    let mut values = vec![person(
        "Software\\Microsoft\\CTF\\LangBar".to_owned(),
        "ShowStatus",
        ValueData::Number(BAR_IS_HIDDEN),
    )];
    for name in ["InputServiceEnabled", "InputServiceEnabledForCCI"] {
        let place = "SOFTWARE\\Microsoft\\Input".to_owned();
        values.push(machine(
            place,
            name,
            ValueData::Number(HAS_NO_INPUT_SERVICE),
        ));
    }
    for classes in CLASSES {
        let class = format!("{classes}\\CLSID\\{service}");
        let server = format!("{class}\\InprocServer32");
        values.extend([
            machine(class, "", text(TITLE)),
            machine(
                server.clone(),
                "",
                text(&format!("C:\\Windows\\System32\\{NAME}")),
            ),
            machine(server, "ThreadingModel", text("Apartment")),
        ]);
    }
    let known = format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{service}");
    values.push(machine(known.clone(), "Enable", text("1")));
    for category in std::iter::once(KEYBOARDS).chain(ABILITIES).map(braced) {
        let kinds = format!("{known}\\Category");
        for key in [
            format!("{kinds}\\Category\\{category}\\{service}"),
            format!("{kinds}\\Item\\{service}\\{category}"),
        ] {
            values.push(machine(key, "", text("")));
        }
    }
    for language in WRITTEN {
        let language = format!("0x{language:08x}");
        let place = format!("{known}\\LanguageProfile\\{language}\\{profile}");
        values.extend([
            machine(place.clone(), "Description", text(TITLE)),
            machine(place, "Enable", ValueData::Number(1)),
        ]);
        let framework = "Software\\Microsoft\\CTF";
        let assembly = format!("{framework}\\Assemblies\\{language}\\{keyboards}");
        let order =
            format!("{framework}\\SortOrder\\AssemblyItem\\{language}\\{keyboards}\\00000000");
        let enabled =
            format!("{framework}\\TIP\\{service}\\LanguageProfile\\{language}\\{profile}");
        values.extend([
            person(assembly.clone(), "Default", text(&service)),
            person(assembly.clone(), "Profile", text(&profile)),
            person(assembly, "KeyboardLayout", ValueData::Number(0)),
            person(order.clone(), "CLSID", text(&service)),
            person(order.clone(), "Profile", text(&profile)),
            person(order, "KeyboardLayout", ValueData::Number(0)),
            person(enabled, "Enable", ValueData::Number(1)),
        ]);
    }
    values
}

const WRITTEN: [u16; 6] = [0x0404, 0x0804, 0x0c04, 0x1004, 0x0411, 0x0412];
