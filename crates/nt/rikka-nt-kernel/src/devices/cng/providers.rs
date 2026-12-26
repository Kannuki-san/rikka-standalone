use rikka_nt_abi::NtStatus;

use super::packed::{NONE, Packed, texts};
use super::{half, strings, text};
use crate::registry::Key;
use crate::session::Session;

const PROVIDERS: &str =
    "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Cryptography\\Providers";
const PREFERRED: &str = "Microsoft Primitive Provider";
const ANY_INTERFACE: u32 = 0;

#[derive(Debug)]
pub(super) struct Provider {
    interface: u32,
    algorithm: String,
    pub(super) name: String,
    library: String,
}

struct Interface {
    number: u32,
    flags: u32,
    functions: Vec<String>,
}

struct Library {
    image: String,
    interfaces: Vec<Interface>,
}

impl Library {
    const FOR_PROGRAMS: &str = "UM";
    const FOR_KERNEL: &str = "KM";

    fn read(provider: &str, user: &str) -> Option<Self> {
        let registry = &Session::current().registry;
        let path = format!("{PROVIDERS}\\{provider}\\{user}");
        let key = registry.open(None, &path).ok()?;
        let image = strings(&key.value("Image")?.data).into_iter().next()?;
        let names = key.subkey_names().unwrap_or_default();
        let interfaces = names.iter().filter_map(|name| {
            let below = key.subkey(name).ok()??;
            Some(Interface::read(u32::from_str_radix(name, 16).ok()?, &below))
        });
        Some(Self {
            interfaces: interfaces.collect(),
            image,
        })
    }

    fn pack(&self, wanted: u32, packed: &mut Packed) -> u64 {
        const LEN: usize = 0x18;
        const INTERFACE_LEN: usize = 0x18;
        let at = packed.reserve(LEN);
        let image = packed.text(&self.image);
        packed.put(at, image);
        let is_wanted =
            |interface: &&Interface| matches!(wanted, ANY_INTERFACE) || interface.number == wanted;
        let interfaces: Vec<_> = self.interfaces.iter().filter(is_wanted).collect();
        packed.list(at + 8, &interfaces, |packed, interface| {
            let at = packed.reserve(INTERFACE_LEN);
            let number_and_flags = u64::from(interface.flags) << 32 | u64::from(interface.number);
            packed.put(at, number_and_flags);
            packed.list(at + 8, &interface.functions, |packed, function| {
                packed.text(function)
            });
            at as u64
        });
        at as u64
    }
}

impl Interface {
    fn read(number: u32, key: &Key) -> Self {
        let functions = key.value("Functions");
        let flags = key.value("Flags").and_then(|flags| half(&flags.data, 0));
        Self {
            number,
            flags: flags.unwrap_or_default(),
            functions: functions.map_or(Vec::new(), |list| strings(&list.data)),
        }
    }
}

fn names() -> Vec<String> {
    let providers = Session::current().registry.open(None, PROVIDERS);
    let names = providers.and_then(|providers| providers.subkey_names());
    let mut names = names.unwrap_or_default().to_vec();
    names.sort_by_key(|name| name != PREFERRED);
    names
}

pub(super) fn resolve(
    interface: u32,
    algorithm: Option<&str>,
    wanted: Option<&str>,
) -> Vec<Provider> {
    let is_wanted = |name: &String| wanted.is_none_or(|wanted| wanted.eq_ignore_ascii_case(name));
    let mut found = Vec::new();
    for name in names().into_iter().filter(is_wanted) {
        let Some(library) = Library::read(&name, Library::FOR_PROGRAMS) else {
            continue;
        };
        for known in library.interfaces {
            if interface != ANY_INTERFACE && interface != known.number {
                continue;
            }
            for function in known.functions {
                if algorithm.is_none_or(|wanted| wanted.eq_ignore_ascii_case(&function)) {
                    found.push(Provider {
                        interface: known.number,
                        algorithm: function,
                        name: name.clone(),
                        library: library.image.clone(),
                    });
                }
            }
        }
    }
    found
}

pub(super) fn references(providers: &[Provider]) -> Vec<u8> {
    const LIST_LEN: usize = 0x10;
    const PROVIDER_LEN: usize = 0x38;
    const IMAGE_LEN: usize = 0x10;
    let mut packed = Packed::default();
    let list = packed.reserve(LIST_LEN);
    packed.list(list, providers, |packed, provider| {
        let at = packed.reserve(PROVIDER_LEN);
        let algorithm = packed.text(&provider.algorithm);
        let name = packed.text(&provider.name);
        let library = packed.text(&provider.library);
        let image = packed.reserve(IMAGE_LEN);
        packed.put(image, library);
        for (field, value) in [
            (0x00, provider.interface.into()),
            (0x08, algorithm),
            (0x10, name),
            (0x18, 0),
            (0x20, NONE),
            (0x28, image as u64),
            (0x30, NONE),
        ] {
            packed.put(at + field, value);
        }
        at as u64
    });
    packed.into_bytes()
}

pub(super) fn list() -> Vec<u8> {
    texts(&names())
}

pub(super) fn registration(request: &[u8]) -> Result<Vec<u8>, NtStatus> {
    const NAME_AT: usize = 0x08;
    const USER_AT: usize = 0x10;
    const INTERFACE_AT: usize = 0x14;
    const FOR_PROGRAMS: u32 = 1;
    const FOR_KERNEL: u32 = 2;
    const LEN: usize = 0x20;
    let name = text(request, NAME_AT)?.ok_or(NtStatus::INVALID_PARAMETER)?;
    let users = half(request, USER_AT).ok_or(NtStatus::INVALID_PARAMETER)?;
    let interface = half(request, INTERFACE_AT).ok_or(NtStatus::INVALID_PARAMETER)?;
    if !names()
        .iter()
        .any(|known| known.eq_ignore_ascii_case(&name))
    {
        return Err(NtStatus::NOT_FOUND);
    }
    let mut packed = Packed::default();
    let at = packed.reserve(LEN);
    packed.put(at + 8, NONE);
    for (place, user, folder) in [
        (0x10, FOR_PROGRAMS, Library::FOR_PROGRAMS),
        (0x18, FOR_KERNEL, Library::FOR_KERNEL),
    ] {
        let library = Library::read(&name, folder).filter(|_| users & user != 0);
        let library = library.map_or(NONE, |library| library.pack(interface, &mut packed));
        packed.put(at + place, library);
    }
    Ok(packed.into_bytes())
}
