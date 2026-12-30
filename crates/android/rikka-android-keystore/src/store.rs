use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use rikka_android_interfaces::android::hardware::security::keymint::{
    Algorithm, BlockMode, Digest, EcCurve, HardwareAuthenticatorType, KeyOrigin, KeyParameter,
    KeyParameterValue, KeyPurpose, PaddingMode, SecurityLevel, Tag,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) number: i64,
    pub(crate) alias: String,
    #[serde(with = "bytes")]
    pub(crate) secret: Option<Vec<u8>>,
    pub(crate) parameters: Vec<Kept>,
    #[serde(with = "bytes")]
    pub(crate) certificate: Option<Vec<u8>>,
    #[serde(with = "bytes")]
    pub(crate) chain: Option<Vec<u8>>,
    pub(crate) modified: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Kept(i32, u8, pub(crate) Value);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Value {
    Number(i64),
    #[serde(with = "text")]
    Bytes(Vec<u8>),
}

mod text {
    use super::STANDARD;
    use base64::Engine as _;
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&STANDARD.encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(from)?;
        STANDARD.decode(text).map_err(D::Error::custom)
    }
}

mod bytes {
    use super::STANDARD;
    use base64::Engine as _;
    use serde::{Deserialize as _, Deserializer, Serialize as _, Serializer, de::Error as _};

    pub(super) fn serialize<S: Serializer>(
        bytes: &Option<Vec<u8>>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        bytes
            .as_ref()
            .map(|bytes| STANDARD.encode(bytes))
            .serialize(to)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        let text = Option::<String>::deserialize(from)?;
        text.map(|text| STANDARD.decode(text).map_err(D::Error::custom))
            .transpose()
    }
}

macro_rules! kinds {
    ($($number:literal: $variant:ident($kind:ident),)*) => {
        pub(crate) fn keep(parameter: &KeyParameter) -> Option<Kept> {
            let (kind, value) = match parameter.value.as_ref()? {
                $(KeyParameterValue::$variant(value) => ($number, Value::Number(value.0.into())),)*
                KeyParameterValue::Invalid(value) => (0, Value::Number((*value).into())),
                KeyParameterValue::BoolValue(value) => (10, Value::Number((*value).into())),
                KeyParameterValue::Integer(value) => (11, Value::Number((*value).into())),
                KeyParameterValue::LongInteger(value) => (12, Value::Number(*value)),
                KeyParameterValue::DateTime(value) => (13, Value::Number(*value)),
                KeyParameterValue::Blob(value) => {
                    (14, Value::Bytes(value.clone().unwrap_or_default()))
                },
            };
            Some(Kept(parameter.tag.0, kind, value))
        }

        fn restore(Kept(tag, kind, value): &Kept) -> KeyParameter {
            let number = match value {
                Value::Number(number) => *number,
                Value::Bytes(_) => 0,
            };
            let value = match (kind, value) {
                $(($number, _) => KeyParameterValue::$variant($kind(number as _)),)*
                (10, _) => KeyParameterValue::BoolValue(number != 0),
                (11, _) => KeyParameterValue::Integer(number as i32),
                (12, _) => KeyParameterValue::LongInteger(number),
                (13, _) => KeyParameterValue::DateTime(number),
                (_, Value::Bytes(bytes)) => KeyParameterValue::Blob(Some(bytes.clone())),
                _ => KeyParameterValue::Invalid(number as i32),
            };
            KeyParameter {
                tag: Tag(*tag),
                value: Some(value),
            }
        }
    };
}

kinds! {
    1: Algorithm(Algorithm),
    2: BlockMode(BlockMode),
    3: PaddingMode(PaddingMode),
    4: Digest(Digest),
    5: EcCurve(EcCurve),
    6: Origin(KeyOrigin),
    7: KeyPurpose(KeyPurpose),
    8: HardwareAuthenticatorType(HardwareAuthenticatorType),
    9: SecurityLevel(SecurityLevel),
}

impl Entry {
    pub(crate) fn new(alias: String, parameters: &[KeyParameter], modified: i64) -> Self {
        Self {
            number: 0,
            alias,
            secret: None,
            parameters: parameters.iter().filter_map(keep).collect(),
            certificate: None,
            chain: None,
            modified,
        }
    }

    pub(crate) fn parameters(&self) -> Vec<KeyParameter> {
        self.parameters.iter().map(restore).collect()
    }
}

#[derive(Debug)]
pub(crate) struct Store {
    folder: PathBuf,
    known: BTreeMap<u32, Vec<Entry>>,
}

impl Store {
    pub(crate) fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            known: BTreeMap::new(),
        }
    }

    fn file(&self, user: u32) -> PathBuf {
        self.folder.join(format!("{user}.json"))
    }

    fn root_file(&self, user: u32) -> PathBuf {
        self.folder.join(format!("{user}-root.json"))
    }

    pub(crate) fn root(&self, user: u32) -> io::Result<Option<Entry>> {
        read(&self.root_file(user))
    }

    pub(crate) fn save_root(&self, user: u32, root: &Entry) -> io::Result<()> {
        self.write(self.root_file(user), &serde_json::to_vec(root)?)
    }

    fn write(&self, file: PathBuf, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        rikka_fs::Replace::new(file).private().write(bytes)
    }

    pub(crate) fn of(&mut self, user: u32) -> io::Result<&mut Vec<Entry>> {
        if !self.known.contains_key(&user) {
            let entries = read(&self.file(user))?;
            self.known.insert(user, entries.unwrap_or_default());
        }
        Ok(self.known.entry(user).or_default())
    }

    pub(crate) fn save(&self, user: u32) -> io::Result<()> {
        let entries = self.known.get(&user);
        let bytes = serde_json::to_vec(&entries.map(Vec::as_slice).unwrap_or_default())?;
        self.write(self.file(user), &bytes)
    }

    pub(crate) fn forget(&mut self, user: u32) -> io::Result<()> {
        self.known.remove(&user);
        let files = [self.file(user), self.root_file(user)];
        files
            .into_iter()
            .try_for_each(|file| match fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            })
    }
}

fn read<T: DeserializeOwned>(file: &Path) -> io::Result<Option<T>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
