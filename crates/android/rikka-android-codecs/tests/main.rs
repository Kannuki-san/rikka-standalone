use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};

use rikka_android_binder::{Binder, Caller, Error, Result};
use rikka_android_codecs::{DESCRIPTION, Images, Param, params, store};
use rikka_android_interfaces::android::hardware::media::c2::i_component_store::ComponentTraits;
use rikka_android_interfaces::android::hardware::media::c2::i_configurable::{
    ConfigResult, QueryResult,
};
use rikka_android_interfaces::android::hardware::media::c2::status::{BAD_STATE, NOT_FOUND};
use rikka_android_interfaces::android::hardware::media::c2::{
    IComponentInterface, IComponentInterfaceProxy, IComponentInterfaceServer, IComponentListener,
    IComponentListenerServer, IComponentProxy, IComponentStore, IComponentStoreProxy,
    IComponentStoreServer, IConfigurable, IConfigurableProxy, IConfigurableServer, Params,
    WorkBundle,
};
use rikka_android_types::HardwareBuffer;

const SOME_SIZE: u32 = 0xd200_1800;

#[derive(Clone, Default)]
struct Software {
    asked_for: Arc<Mutex<Vec<String>>>,
    known: Arc<Mutex<BTreeMap<u32, Vec<u32>>>>,
}

impl IComponentStore for Software {
    const INTERFACE_VERSION: i32 = 2;

    fn create_interface(&self, _: Caller, name: Option<String>) -> Result<Option<Binder>> {
        self.asked_for.lock().unwrap().extend(name);
        let interface = IComponentInterfaceServer(self.clone());
        Ok(Some(Binder::new(interface)))
    }

    fn list_components(&self, _: Caller) -> Result<Vec<ComponentTraits>> {
        Ok(Vec::new())
    }
}

impl IComponentInterface for Software {
    const INTERFACE_VERSION: i32 = 2;

    fn get_configurable(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(Binder::new(IConfigurableServer(self.clone()))))
    }
}

impl IConfigurable for Software {
    const INTERFACE_VERSION: i32 = 2;

    fn get_name(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some("software".to_owned()))
    }

    fn config(&self, _: Caller, wanted: Option<Params>, _: bool) -> Result<Option<ConfigResult>> {
        let blob = wanted.and_then(|wanted| wanted.params).unwrap_or_default();
        let changed = params(&blob).into_iter();
        let mut known = self.known.lock().unwrap();
        known.extend(changed.map(|param| (param.index, param.words)));
        Ok(Some(ConfigResult {
            params: Some(Params { params: Some(blob) }),
            failures: Vec::new(),
            status: Some(Default::default()),
        }))
    }

    fn query(&self, _: Caller, indices: Vec<i32>, _: bool) -> Result<Option<QueryResult>> {
        let known = self.known.lock().unwrap();
        let found = indices.iter().filter_map(|index| {
            let index = *index as u32;
            let words = known.get(&index)?.clone();
            Some(Param { index, words })
        });
        let found: Vec<_> = found.collect();
        Ok(Some(QueryResult {
            params: Some(Params {
                params: Some(Param::blob(&found)),
            }),
            status: Some(Default::default()),
        }))
    }
}

struct NoImages;

impl Images for NoImages {
    fn image(&self, _: u32, _: u32, _: i32) -> io::Result<HardwareBuffer> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

struct Listener;

impl IComponentListener for Listener {
    const INTERFACE_VERSION: i32 = 2;
}

fn store_over(software: &Software) -> IComponentStoreProxy {
    let software = Binder::new(IComponentStoreServer(software.clone()));
    IComponentStoreProxy(store(move || Some(software.clone()), NoImages))
}

fn code<T>(result: Result<T>) -> Option<i32> {
    match result {
        Err(Error::Exception { code, .. }) => Some(code),
        _ => None,
    }
}

#[test]
fn parameters_travel() {
    let sent = [
        Param {
            index: SOME_SIZE,
            words: vec![1920, 1080],
        },
        Param {
            index: 7,
            words: vec![1, 2, 3],
        },
        Param {
            index: 8,
            words: vec![],
        },
    ];
    let blob = Param::blob(&sent);
    assert_eq!(params(&blob), sent);
    assert!(blob.len().is_multiple_of(8));
    assert_eq!(params(&blob[..30]), sent[..1]);
    assert_eq!(params(&[4, 0, 0, 0, 1, 0, 0, 0]), []);
}

#[test]
fn the_software_decoder_answers_for_what_can_be_told() {
    let software = Software::default();
    let store = store_over(&software);
    let name = "c2.rikka.avc.decoder".to_owned();
    let interface = store.create_interface(&Some(name.clone())).unwrap();
    let interface = IComponentInterfaceProxy(interface.unwrap());
    let settings = IConfigurableProxy(interface.get_configurable().unwrap().unwrap());
    assert_eq!(settings.get_name().unwrap(), Some(name));

    let size = Param {
        index: SOME_SIZE,
        words: vec![640, 480],
    };
    let wanted = Params {
        params: Some(Param::blob([&size])),
    };
    settings.config(&Some(wanted), &true).unwrap();
    let found = settings.query(&vec![SOME_SIZE as i32], &true).unwrap();
    let found = found.unwrap().params.unwrap().params.unwrap();
    assert_eq!(params(&found), [size]);
    let asked_for = software.asked_for.lock().unwrap();
    assert_eq!(*asked_for, ["c2.android.avc.decoder"]);
}

#[test]
fn unknown_decoders_are_not_found() {
    let store = store_over(&Software::default());
    let name = Some("c2.rikka.mpeg2.decoder".to_owned());
    let listener = Some(Binder::new(IComponentListenerServer(Listener)));
    assert_eq!(code(store.create_interface(&name)), Some(NOT_FOUND));
    let component = store.create_component(&name, &listener, &None);
    assert_eq!(code(component), Some(NOT_FOUND));
}

#[test]
fn a_decoder_at_rest_takes_no_work() {
    let store = store_over(&Software::default());
    let name = Some("c2.rikka.av1.decoder".to_owned());
    let listener = Some(Binder::new(IComponentListenerServer(Listener)));
    let component = store.create_component(&name, &listener, &None).unwrap();
    let component = IComponentProxy(component.unwrap());
    let queued = component.queue(&Some(WorkBundle::default()));
    assert_eq!(code(queued), Some(BAD_STATE));
    assert_eq!(code(component.flush()), Some(BAD_STATE));
    component.stop().unwrap();
    component.release().unwrap();
}

#[test]
fn every_decoder_is_described() {
    let store = store_over(&Software::default());
    for line in DESCRIPTION.lines() {
        let name = line.trim().strip_prefix("<MediaCodec name=\"");
        let Some((name, _)) = name.and_then(|name| name.split_once('"')) else {
            continue;
        };
        assert!(
            store.create_interface(&Some(name.to_owned())).is_ok(),
            "{name}"
        );
    }
}
