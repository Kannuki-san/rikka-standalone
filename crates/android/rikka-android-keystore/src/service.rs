use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rikka_android_binder::{Binder, Caller};
use rikka_android_interfaces::android::hardware::security::keymint::{
    KeyOrigin, KeyParameter, KeyParameterValue, KeyPurpose, SecurityLevel, Tag,
};
use rikka_android_interfaces::android::system::keystore2::{
    AuthenticatorSpec, Authorization, CreateOperationResponse, Domain, IKeystoreOperation,
    IKeystoreOperationServer, IKeystoreSecurityLevel, IKeystoreSecurityLevelServer,
    IKeystoreService, IKeystoreServiceServer, KeyDescriptor, KeyEntryResponse, KeyMetadata,
    KeyParameters,
};
use rikka_sync::Mutex;

use crate::certificate::certificate;
use crate::error::{Refusal, Result};
use crate::material::Material;
use crate::operation::Operation;
use crate::parameters::{Parameters, tag};
use crate::store::{Entry, Store};

const VERSION: i32 = 5;

/// The keys of all apps.
#[derive(Clone, Debug)]
pub struct Keystore(Arc<Mutex<Store>>);

/// Opens the store in a folder, and returns it with the service apps reach it
/// over.
#[must_use]
pub fn keystore(folder: &Path) -> (Keystore, Binder) {
    let store = Keystore(Arc::new(Mutex::new(Store::new(folder.to_owned()))));
    let service = Binder::new(IKeystoreServiceServer(Service(store.clone())));
    (store, service)
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

fn is_meant(entry: &Entry, key: &KeyDescriptor) -> bool {
    match key.domain {
        Domain::KEY_ID => entry.number == key.nspace,
        _ => Some(&entry.alias) == key.alias.as_ref(),
    }
}

impl Entry {
    fn descriptor(&self) -> KeyDescriptor {
        KeyDescriptor {
            domain: Domain::KEY_ID,
            nspace: self.number,
            alias: None,
            blob: None,
        }
    }

    fn metadata(&self) -> KeyMetadata {
        let authorizations = self
            .parameters()
            .into_iter()
            .map(|parameter| Authorization {
                security_level: SecurityLevel::SOFTWARE,
                key_parameter: Some(parameter),
            });
        KeyMetadata {
            key: Some(self.descriptor()),
            key_security_level: SecurityLevel::SOFTWARE,
            authorizations: authorizations.collect(),
            certificate: self.certificate.clone(),
            certificate_chain: self.chain.clone(),
            modification_time_ms: self.modified,
        }
    }
}

impl Keystore {
    /// Forgets all keys of an app that is gone.
    pub fn forget(&self, user: u32) -> std::io::Result<()> {
        self.0.lock().forget(user)
    }

    fn find(&self, user: u32, key: Option<KeyDescriptor>) -> Result<Entry> {
        let key = key.ok_or(Refusal::KeyNotFound)?;
        let mut store = self.0.lock();
        let found = store.of(user)?.iter().find(|entry| is_meant(entry, &key));
        Ok(found.cloned().ok_or(Refusal::KeyNotFound)?)
    }

    /// Keeps a key in place of one with the same name.
    fn put(&self, user: u32, mut entry: Entry) -> Result<Entry> {
        let mut store = self.0.lock();
        let entries = store.of(user)?;
        entries.retain(|known| known.alias != entry.alias);
        let largest = entries.iter().map(|known| known.number).max();
        entry.number = largest.unwrap_or(0).max(entry.modified) + 1;
        entries.push(entry.clone());
        store.save(user)?;
        Ok(entry)
    }

    fn remove(&self, user: u32, key: Option<KeyDescriptor>) -> Result<()> {
        let key = key.ok_or(Refusal::KeyNotFound)?;
        let mut store = self.0.lock();
        let entries = store.of(user)?;
        let before = entries.len();
        entries.retain(|entry| !is_meant(entry, &key));
        if entries.len() == before {
            return Err(Refusal::KeyNotFound.into());
        }
        Ok(store.save(user)?)
    }

    fn list(&self, user: u32, past: Option<&str>) -> Result<Vec<KeyDescriptor>> {
        let mut store = self.0.lock();
        let mut aliases: Vec<_> = store
            .of(user)?
            .iter()
            .map(|entry| entry.alias.clone())
            .filter(|alias| past.is_none_or(|past| alias.as_str() > past))
            .collect();
        aliases.sort_unstable();
        let listed = aliases.into_iter().map(|alias| KeyDescriptor {
            domain: Domain::APP,
            nspace: user.into(),
            alias: Some(alias),
            blob: None,
        });
        Ok(listed.collect())
    }

    fn add(
        &self,
        user: u32,
        key: Option<KeyDescriptor>,
        material: &Material,
        wanted: &[KeyParameter],
        origin: KeyOrigin,
    ) -> Result<KeyMetadata> {
        let alias = key.and_then(|key| key.alias);
        let alias = alias.ok_or(Refusal::InvalidArgument)?;
        let parameters = Parameters(wanted);
        let created = now();
        let kept = wanted
            .iter()
            .filter(|parameter| !tag::PASSING.contains(&parameter.tag.0));
        let mut kept: Vec<_> = kept.cloned().collect();
        let added = [
            (Tag::ORIGIN, KeyParameterValue::Origin(origin)),
            (Tag::CREATION_DATETIME, KeyParameterValue::DateTime(created)),
        ];
        let size = KeyParameterValue::Integer(material.size());
        let size = (!parameters.has(tag::KEY_SIZE)).then_some((Tag::KEY_SIZE, size));
        kept.extend(
            added
                .into_iter()
                .chain(size)
                .map(|(tag, value)| KeyParameter {
                    tag,
                    value: Some(value),
                }),
        );
        let can_sign = parameters.has_purpose(KeyPurpose::SIGN);
        let entry = Entry {
            secret: Some(material.export()?),
            certificate: certificate(material, parameters, can_sign)?,
            ..Entry::new(alias, &kept, created)
        };
        Ok(self.put(user, entry)?.metadata())
    }
}

struct Service(Keystore);

impl IKeystoreService for Service {
    const INTERFACE_VERSION: i32 = VERSION;

    fn get_security_level(&self, _: Caller, level: SecurityLevel) -> Result<Option<Binder>> {
        match level {
            SecurityLevel::SOFTWARE | SecurityLevel::TRUSTED_ENVIRONMENT => {
                let keys = Keys(self.0.clone());
                Ok(Some(Binder::new(IKeystoreSecurityLevelServer(keys))))
            }
            _ => Err(Refusal::NoSuchHardware.into()),
        }
    }

    fn get_key_entry(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
    ) -> Result<Option<KeyEntryResponse>> {
        let entry = self.0.find(caller.user, key)?;
        let keys = entry
            .secret
            .is_some()
            .then(|| Binder::new(IKeystoreSecurityLevelServer(Keys(self.0.clone()))));
        Ok(Some(KeyEntryResponse {
            i_security_level: keys,
            metadata: Some(entry.metadata()),
        }))
    }

    fn update_subcomponent(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        certificate: Option<Vec<u8>>,
        chain: Option<Vec<u8>>,
    ) -> Result<()> {
        let key = key.ok_or(Refusal::KeyNotFound)?;
        let mut store = self.0.0.lock();
        let entries = store.of(caller.user)?;
        if let Some(entry) = entries.iter_mut().find(|entry| is_meant(entry, &key)) {
            entry.certificate = certificate;
            entry.chain = chain;
            entry.modified = now();
            return Ok(store.save(caller.user)?);
        }
        drop(store);
        let alias = key.alias.ok_or(Refusal::KeyNotFound)?;
        let entry = Entry {
            certificate,
            chain,
            ..Entry::new(alias, &[], now())
        };
        self.0.put(caller.user, entry).map(drop)
    }

    fn list_entries(&self, caller: Caller, _: Domain, _: i64) -> Result<Vec<KeyDescriptor>> {
        self.0.list(caller.user, None)
    }

    fn list_entries_batched(
        &self,
        caller: Caller,
        _: Domain,
        _: i64,
        past: Option<String>,
    ) -> Result<Vec<KeyDescriptor>> {
        self.0.list(caller.user, past.as_deref())
    }

    fn get_number_of_entries(&self, caller: Caller, _: Domain, _: i64) -> Result<i32> {
        Ok(self.0.list(caller.user, None)?.len() as i32)
    }

    fn delete_key(&self, caller: Caller, key: Option<KeyDescriptor>) -> Result<()> {
        self.0.remove(caller.user, key)
    }

    fn grant(
        &self,
        _: Caller,
        _: Option<KeyDescriptor>,
        _: i32,
        _: i32,
    ) -> Result<Option<KeyDescriptor>> {
        Err(Refusal::Unimplemented.into())
    }
}

/// Makes keys, and has them used.
struct Keys(Keystore);

impl IKeystoreSecurityLevel for Keys {
    const INTERFACE_VERSION: i32 = VERSION;

    fn create_operation(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        parameters: Vec<KeyParameter>,
        _: bool,
    ) -> Result<Option<CreateOperationResponse>> {
        let entry = self.0.find(caller.user, key)?;
        let made_with = entry.parameters();
        let secret = entry.secret.as_deref().ok_or(Refusal::InvalidKey)?;
        let material = Material::import(Parameters(&made_with), secret)?;
        let (operation, told) =
            Operation::begin(material, Parameters(&made_with), Parameters(&parameters))?;
        let operation = Running(Mutex::new(Some(operation)));
        Ok(Some(CreateOperationResponse {
            i_operation: Some(Binder::new(IKeystoreOperationServer(operation))),
            operation_challenge: None,
            parameters: (!told.is_empty()).then_some(KeyParameters {
                key_parameter: told,
            }),
            upgraded_blob: None,
        }))
    }

    fn generate_key(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        _: Option<KeyDescriptor>,
        parameters: Vec<KeyParameter>,
        _: i32,
        _: Option<Vec<u8>>,
    ) -> Result<Option<KeyMetadata>> {
        let material = Material::generate(Parameters(&parameters))?;
        let origin = KeyOrigin::GENERATED;
        let made = self.0.add(caller.user, key, &material, &parameters, origin);
        made.map(Some)
    }

    fn import_key(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        _: Option<KeyDescriptor>,
        parameters: Vec<KeyParameter>,
        _: i32,
        bytes: Option<Vec<u8>>,
    ) -> Result<Option<KeyMetadata>> {
        let bytes = bytes.unwrap_or_default();
        let material = Material::import(Parameters(&parameters), &bytes)?;
        let origin = KeyOrigin::IMPORTED;
        let made = self.0.add(caller.user, key, &material, &parameters, origin);
        made.map(Some)
    }

    fn delete_key(&self, caller: Caller, key: Option<KeyDescriptor>) -> Result<()> {
        self.0.remove(caller.user, key)
    }

    fn import_wrapped_key(
        &self,
        _: Caller,
        _: Option<KeyDescriptor>,
        _: Option<KeyDescriptor>,
        _: Option<Vec<u8>>,
        _: Vec<KeyParameter>,
        _: Vec<AuthenticatorSpec>,
    ) -> Result<Option<KeyMetadata>> {
        Err(Refusal::Unimplemented.into())
    }
}

/// A use of a key that goes on, until it is finished or given up.
struct Running(Mutex<Option<Operation>>);

impl Running {
    fn with(&self, act: impl FnOnce(&mut Operation)) -> Result<()> {
        let mut operation = self.0.lock();
        let operation = operation.as_mut().ok_or(Refusal::InvalidArgument)?;
        act(operation);
        Ok(())
    }
}

impl IKeystoreOperation for Running {
    const INTERFACE_VERSION: i32 = VERSION;

    fn update_aad(&self, _: Caller, bytes: Option<Vec<u8>>) -> Result<()> {
        self.with(|operation| operation.associate(&bytes.unwrap_or_default()))
    }

    fn update(&self, _: Caller, bytes: Option<Vec<u8>>) -> Result<Option<Vec<u8>>> {
        self.with(|operation| operation.update(&bytes.unwrap_or_default()))?;
        Ok(None)
    }

    fn finish(
        &self,
        _: Caller,
        bytes: Option<Vec<u8>>,
        signature: Option<Vec<u8>>,
    ) -> Result<Option<Vec<u8>>> {
        let operation = self.0.lock().take();
        let mut operation = operation.ok_or(Refusal::InvalidArgument)?;
        operation.update(&bytes.unwrap_or_default());
        operation.finish(signature.as_deref()).map(Some)
    }

    fn abort(&self, _: Caller) -> Result<()> {
        self.0.lock().take();
        Ok(())
    }
}
