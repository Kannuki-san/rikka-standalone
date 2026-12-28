use std::collections::BTreeMap;
use std::sync::LazyLock;

use rikka_nt_kernel::subsystem::User;
use rikka_nt_shared::{Mutex, Private};

use crate::handles::give;
use crate::machine::gpus;
use crate::settings::{BASE, Profiles};
use crate::status::{Answer, Status};
use crate::structures::{Application, Lent, Profile, Setting, Structure, WideText};

#[derive(Debug, Default)]
struct Sessions {
    saved: Profiles,
    open: BTreeMap<u64, Profiles>,
}

static SESSIONS: LazyLock<Mutex<Sessions>> = LazyLock::new(Mutex::default);

fn with_all<T>(work: impl FnOnce(&mut Sessions) -> Result<T, Status>) -> Result<T, Status> {
    gpus()?;
    let _private = Private::enter();
    work(&mut SESSIONS.lock())
}

fn with<T>(
    session: u64,
    work: impl FnOnce(&mut Profiles) -> Result<T, Status>,
) -> Result<T, Status> {
    with_all(|all| work(all.open.get_mut(&session).ok_or(Status::InvalidHandle)?))
}

pub(crate) fn create_session(to: User<u64>) -> Answer {
    const FIRST: u64 = 0x4_0000;
    const STEP: u64 = 0x10;
    let session = with_all(|all| {
        let last = all.open.last_key_value();
        let session = last.map_or(FIRST, |(last, _)| last + STEP);
        all.open.insert(session, Profiles::default());
        Ok(session)
    })?;
    give(session, to)
}

pub(crate) fn destroy_session(session: u64) -> Answer {
    with_all(|all| {
        let closed = all.open.remove(&session);
        closed.map(drop).ok_or(Status::InvalidHandle)
    })
}

pub(crate) fn load(session: u64) -> Answer {
    with_all(|all| {
        let open = all.open.get_mut(&session).ok_or(Status::InvalidHandle)?;
        open.clone_from(&all.saved);
        Ok(())
    })
}

pub(crate) fn save(session: u64) -> Answer {
    with_all(|all| {
        let open = all.open.get(&session).ok_or(Status::InvalidHandle)?;
        all.saved.clone_from(open);
        Ok(())
    })
}

pub(crate) fn restore_all(session: u64) -> Answer {
    with(session, |profiles| {
        *profiles = Profiles::default();
        Ok(())
    })
}

pub(crate) fn base_profile(session: u64, to: User<u64>) -> Answer {
    with(session, |_| Ok(()))?;
    give(BASE.into(), to)
}

pub(crate) fn create_profile(session: u64, profile: User<Profile>, to: User<u64>) -> Answer {
    let profile = Lent::take(profile)?.value;
    let number = with(session, |profiles| profiles.create(&profile))?;
    give(number.into(), to)
}

pub(crate) fn delete_profile(session: u64, profile: u32) -> Answer {
    with(session, |profiles| profiles.remove(profile))
}

pub(crate) fn profile_info(session: u64, profile: u32, to: User<Profile>) -> Answer {
    let mut lent = Lent::take(to)?;
    with(session, |profiles| {
        profiles.get(profile)?.describe(&mut lent.value);
        Ok(())
    })?;
    lent.give_back()
}

pub(crate) fn profile_named(session: u64, name: User<WideText>, to: User<u64>) -> Answer {
    let name = read_text(name)?;
    let number = with(session, |profiles| profiles.named(&name))?;
    give(number.into(), to)
}

pub(crate) fn profiles(session: u64, index: u32, to: User<u64>) -> Answer {
    let number = with(session, |profiles| {
        let mut numbers = profiles.numbers();
        numbers.nth(index as usize).ok_or(Status::EndEnumeration)
    })?;
    give(number.into(), to)
}

pub(crate) fn profile_count(session: u64, to: User<u32>) -> Answer {
    let count = with(session, |profiles| Ok(profiles.numbers().len()))?;
    Ok(to.write(count as u32)?)
}

fn read_text(at: User<WideText>) -> Result<String, Status> {
    let units = at.cast::<u16>();
    let mut text = Vec::new();
    for index in 0..size_of::<WideText>() / size_of::<u16>() {
        match units.at(index).read()? {
            0 => break,
            unit => text.push(unit),
        }
    }
    Ok(String::from_utf16_lossy(&text))
}

fn replace<T: Structure>(to: User<T>, value: &T, set_word: fn(&mut T, u32)) -> Answer {
    let mut lent = Lent::take(to)?;
    let word = lent.word();
    lent.value = *value;
    set_word(&mut lent.value, word);
    lent.give_back()
}

fn list<T: Structure>(
    all: &[Box<T>],
    first: u32,
    count: User<u32>,
    to: User<T>,
    set_word: fn(&mut T, u32),
) -> Answer {
    let rest = all.get(first as usize..).unwrap_or_default();
    if rest.is_empty() {
        return Err(Status::EndEnumeration);
    }
    let len = rest.len().min(count.read()? as usize);
    let word = to.cast::<u32>().read()?;
    let version = T::VERSIONS.iter().find(|version| version.word() == word);
    let step = version.ok_or(Status::IncompatibleStructVersion)?.len;
    for (index, value) in rest[..len].iter().enumerate() {
        let to = to.byte_offset(index * usize::from(step));
        to.cast::<u32>().write(word)?;
        replace(to, value, set_word)?;
    }
    Ok(count.write(len as u32)?)
}

fn set_application_word(application: &mut Application, word: u32) {
    application.word = word;
}

fn set_setting_word(setting: &mut Setting, word: u32) {
    setting.word = word;
}

pub(crate) fn create_application(
    session: u64,
    profile: u32,
    application: User<Application>,
) -> Answer {
    let application = Lent::take(application)?.value;
    with(session, |profiles| {
        profiles.add_application(profile, Box::new(application))
    })
}

pub(crate) fn delete_application(session: u64, profile: u32, name: User<WideText>) -> Answer {
    let name = read_text(name)?;
    with(session, |profiles| {
        profiles.get_mut(profile)?.remove_application(&name)
    })
}

pub(crate) fn application_info(
    session: u64,
    profile: u32,
    name: User<WideText>,
    to: User<Application>,
) -> Answer {
    let name = read_text(name)?;
    let found = with(session, |profiles| {
        let known = profiles.get(profile)?.application(&name);
        Ok(Box::new(*known.ok_or(Status::ExecutableNotFound)?))
    })?;
    replace(to, &found, set_application_word)
}

pub(crate) fn applications(
    session: u64,
    profile: u32,
    first: u32,
    count: User<u32>,
    to: User<Application>,
) -> Answer {
    let all = with(session, |profiles| {
        Ok(profiles.get(profile)?.applications().to_vec())
    })?;
    list(&all, first, count, to, set_application_word)
}

pub(crate) fn find_application(
    session: u64,
    name: User<WideText>,
    profile: User<u64>,
    to: User<Application>,
) -> Answer {
    let name = read_text(name)?;
    let (number, found) = with(session, |profiles| {
        let (number, known) = profiles.of_program(&name)?;
        Ok((number, Box::new(*known)))
    })?;
    replace(to, &found, set_application_word)?;
    give(number.into(), profile)
}

pub(crate) fn set_setting(session: u64, profile: u32, setting: User<Setting>) -> Answer {
    let mut setting = Lent::take(setting)?.value;
    setting.location = 0;
    setting.is_predefined = 0;
    setting.has_predefined = 0;
    with(session, |profiles| {
        profiles.get_mut(profile)?.set(Box::new(setting));
        Ok(())
    })
}

pub(crate) fn setting(session: u64, profile: u32, id: u32, to: User<Setting>) -> Answer {
    const OF_BASE: u32 = 2;
    let found = with(session, |profiles| {
        if let Some(own) = profiles.get(profile)?.setting(id) {
            return Ok(Box::new(*own));
        }
        let base = profiles.get(BASE)?.setting(id);
        let mut found = Box::new(*base.ok_or(Status::SettingNotFound)?);
        found.location = OF_BASE;
        Ok(found)
    })?;
    replace(to, &found, set_setting_word)
}

pub(crate) fn settings(
    session: u64,
    profile: u32,
    first: u32,
    count: User<u32>,
    to: User<Setting>,
) -> Answer {
    let all = with(session, |profiles| {
        Ok(profiles.get(profile)?.settings().to_vec())
    })?;
    list(&all, first, count, to, set_setting_word)
}

pub(crate) fn delete_setting(session: u64, profile: u32, id: u32) -> Answer {
    with(session, |profiles| {
        profiles.get_mut(profile)?.remove_setting(id)
    })
}

pub(crate) fn restore_profile(session: u64, profile: u32) -> Answer {
    with(session, |profiles| {
        profiles.get_mut(profile)?.clear_settings();
        Ok(())
    })
}

pub(crate) fn unknown_setting() -> Answer {
    gpus()?;
    Err(Status::SettingNotFound)
}
