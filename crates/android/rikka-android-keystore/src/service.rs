use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rikka_android_binder::{Binder, Caller};
use rikka_android_interfaces::android::hardware::security::keymint::{
    Algorithm, EcCurve, KeyOrigin, KeyParameter, KeyParameterValue, KeyPurpose, SecurityLevel, Tag,
};
use rikka_android_interfaces::android::system::keystore2::{
    AuthenticatorSpec, Authorization, CreateOperationResponse, Domain, IKeystoreOperation,
    IKeystoreOperationServer, IKeystoreSecurityLevel, IKeystoreSecurityLevelServer,
    IKeystoreService, IKeystoreServiceServer, KeyDescriptor, KeyEntryResponse, KeyMetadata,
    KeyParameters,
};
use rikka_sync::Mutex;

use crate::attestation::{Platform, attestation};
use crate::certificate::{Issuer, NEVER, certificate, named};
use crate::error::{Refusal, Result};
use crate::material::Material;
use crate::operation::Operation;
use crate::parameters::{Parameters, parameter, tag};
use crate::store::{Entry, Store};

const VERSION: i32 = 5;
const LONGEST_CHALLENGE: usize = 128;
const ROOT: &str = "Rikka Android Keystore Root";

/// The keys of all apps.
#[derive(Clone, Debug)]
pub struct Keystore(Arc<Mutex<Store>>);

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

    fn material(&self) -> Result<Material> {
        let secret = self.secret.as_deref().ok_or(Refusal::InvalidKey)?;
        Material::import(Parameters(&self.parameters()), secret)
    }

    fn issuer(&self) -> Result<Issuer> {
        let certificate = self.certificate.as_deref();
        Issuer::new(self.material()?, certificate.ok_or(Refusal::InvalidKey)?)
    }
}

impl Keystore {
    /// Opens the store in a folder.
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self(Arc::new(Mutex::new(Store::new(folder.to_owned()))))
    }

    /// The service apps reach it over.
    #[must_use]
    pub fn service(&self, platform: impl Platform) -> Binder {
        Binder::new(IKeystoreServiceServer(Keys {
            store: self.clone(),
            platform: Arc::new(platform),
        }))
    }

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

    fn issuer(&self, user: u32, key: KeyDescriptor) -> Result<Issuer> {
        let entry = self.find(user, Some(key))?;
        let parameters = entry.parameters();
        if !Parameters(&parameters).has_purpose(KeyPurpose::ATTEST_KEY) {
            return Err(Refusal::IncompatiblePurpose.into());
        }
        entry.issuer()
    }

    fn root(&self, user: u32) -> Result<Entry> {
        let store = self.0.lock();
        if let Some(root) = store.root(user)? {
            return Ok(root);
        }
        let created = now();
        let parameters = [
            (Tag::ALGORITHM, KeyParameterValue::Algorithm(Algorithm::EC)),
            (Tag::EC_CURVE, KeyParameterValue::EcCurve(EcCurve::P_256)),
            (
                Tag::PURPOSE,
                KeyParameterValue::KeyPurpose(KeyPurpose::ATTEST_KEY),
            ),
            (
                Tag::CERTIFICATE_SUBJECT,
                KeyParameterValue::Blob(Some(named(ROOT))),
            ),
            (
                Tag::CERTIFICATE_NOT_BEFORE,
                KeyParameterValue::DateTime(created),
            ),
            (
                Tag::CERTIFICATE_NOT_AFTER,
                KeyParameterValue::DateTime(NEVER),
            ),
        ];
        let parameters = parameters.map(parameter);
        let material = Material::generate(Parameters(&parameters))?;
        let root = Entry {
            secret: Some(material.export()?),
            certificate: certificate(&material, Parameters(&parameters), None, None)?,
            ..Entry::new(ROOT.to_owned(), &parameters, created)
        };
        store.save_root(user, &root)?;
        Ok(root)
    }
}

fn completed(
    wanted: &[KeyParameter],
    material: &Material,
    origin: KeyOrigin,
    created: i64,
) -> Vec<KeyParameter> {
    let parameters = Parameters(wanted);
    let size = KeyParameterValue::Integer(material.size());
    let size = (!parameters.has(tag::KEY_SIZE)).then_some((Tag::KEY_SIZE, size));
    let curve = material.curve().filter(|_| !parameters.has(tag::EC_CURVE));
    let curve = curve.map(|curve| (Tag::EC_CURVE, KeyParameterValue::EcCurve(curve)));
    let added = [
        (Tag::ORIGIN, KeyParameterValue::Origin(origin)),
        (Tag::CREATION_DATETIME, KeyParameterValue::DateTime(created)),
    ];
    let added = added.into_iter().chain(size).chain(curve).map(parameter);
    let kept = wanted
        .iter()
        .filter(|parameter| !tag::PASSING.contains(&parameter.tag.0));
    kept.cloned().chain(added).collect()
}

struct Voucher {
    certificate: Option<Vec<u8>>,
    chain: Option<Vec<u8>>,
}

#[derive(Clone)]
struct Keys {
    store: Keystore,
    platform: Arc<dyn Platform>,
}

impl Keys {
    fn level(&self) -> Binder {
        Binder::new(IKeystoreSecurityLevelServer(self.clone()))
    }

    fn vouch(
        &self,
        user: u32,
        by: Option<KeyDescriptor>,
        material: &Material,
        wanted: Parameters<'_>,
        kept: &[KeyParameter],
    ) -> Result<Voucher> {
        let challenge = wanted.bytes(tag::ATTESTATION_CHALLENGE);
        let Some(challenge) = challenge.filter(|_| material.is_pair()) else {
            return match by {
                Some(_) => Err(Refusal::ChallengeMissing.into()),
                None => Ok(Voucher {
                    certificate: certificate(material, wanted, None, None)?,
                    chain: None,
                }),
            };
        };
        if challenge.len() > LONGEST_CHALLENGE {
            return Err(Refusal::InvalidInputLength.into());
        }
        let owners = self.platform.owners(user);
        let attestation = attestation(challenge, kept, self.platform.build(), &owners);
        let (issuer, chain) = match by {
            Some(by) => (self.store.issuer(user, by)?, None),
            None => {
                let root = self.store.root(user)?;
                (root.issuer()?, root.certificate)
            }
        };
        Ok(Voucher {
            certificate: certificate(material, wanted, Some(&issuer), Some(attestation))?,
            chain,
        })
    }

    fn add(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        by: Option<KeyDescriptor>,
        material: &Material,
        wanted: &[KeyParameter],
        origin: KeyOrigin,
    ) -> Result<Option<KeyMetadata>> {
        let user = caller.user;
        let alias = key.and_then(|key| key.alias);
        let alias = alias.ok_or(Refusal::InvalidArgument)?;
        let parameters = Parameters(wanted);
        if parameters.has(tag::INCLUDE_UNIQUE_ID) {
            return Err(Refusal::PermissionDenied.into());
        }
        if tag::DEVICE_IDS.into_iter().any(|tag| parameters.has(tag)) {
            return Err(Refusal::CannotAttestIds.into());
        }
        let created = now();
        let kept = completed(wanted, material, origin, created);
        let voucher = self.vouch(user, by, material, parameters, &kept)?;
        let entry = Entry {
            secret: Some(material.export()?),
            certificate: voucher.certificate,
            chain: voucher.chain,
            ..Entry::new(alias, &kept, created)
        };
        Ok(Some(self.store.put(user, entry)?.metadata()))
    }
}

impl IKeystoreService for Keys {
    const INTERFACE_VERSION: i32 = VERSION;

    fn get_security_level(&self, _: Caller, level: SecurityLevel) -> Result<Option<Binder>> {
        match level {
            SecurityLevel::SOFTWARE | SecurityLevel::TRUSTED_ENVIRONMENT => Ok(Some(self.level())),
            _ => Err(Refusal::NoSuchHardware.into()),
        }
    }

    fn get_key_entry(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
    ) -> Result<Option<KeyEntryResponse>> {
        let entry = self.store.find(caller.user, key)?;
        let keys = entry.secret.is_some().then(|| self.level());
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
        let mut store = self.store.0.lock();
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
        self.store.put(caller.user, entry).map(drop)
    }

    fn list_entries(&self, caller: Caller, _: Domain, _: i64) -> Result<Vec<KeyDescriptor>> {
        self.store.list(caller.user, None)
    }

    fn list_entries_batched(
        &self,
        caller: Caller,
        _: Domain,
        _: i64,
        past: Option<String>,
    ) -> Result<Vec<KeyDescriptor>> {
        self.store.list(caller.user, past.as_deref())
    }

    fn get_number_of_entries(&self, caller: Caller, _: Domain, _: i64) -> Result<i32> {
        Ok(self.store.list(caller.user, None)?.len() as i32)
    }

    fn delete_key(&self, caller: Caller, key: Option<KeyDescriptor>) -> Result<()> {
        self.store.remove(caller.user, key)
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

impl IKeystoreSecurityLevel for Keys {
    const INTERFACE_VERSION: i32 = VERSION;

    fn create_operation(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        parameters: Vec<KeyParameter>,
        _: bool,
    ) -> Result<Option<CreateOperationResponse>> {
        let entry = self.store.find(caller.user, key)?;
        let made_with = entry.parameters();
        let material = entry.material()?;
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
        by: Option<KeyDescriptor>,
        parameters: Vec<KeyParameter>,
        _: i32,
        _: Option<Vec<u8>>,
    ) -> Result<Option<KeyMetadata>> {
        let material = Material::generate(Parameters(&parameters))?;
        let origin = KeyOrigin::GENERATED;
        self.add(caller, key, by, &material, &parameters, origin)
    }

    fn import_key(
        &self,
        caller: Caller,
        key: Option<KeyDescriptor>,
        by: Option<KeyDescriptor>,
        parameters: Vec<KeyParameter>,
        _: i32,
        bytes: Option<Vec<u8>>,
    ) -> Result<Option<KeyMetadata>> {
        let bytes = bytes.unwrap_or_default();
        let material = Material::import(Parameters(&parameters), &bytes)?;
        let origin = KeyOrigin::IMPORTED;
        self.add(caller, key, by, &material, &parameters, origin)
    }

    fn delete_key(&self, caller: Caller, key: Option<KeyDescriptor>) -> Result<()> {
        self.store.remove(caller.user, key)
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
