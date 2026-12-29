use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Error, Result};
use rikka_android_interfaces::android::hardware::media::bufferpool2::IClientManagerServer;
use rikka_android_interfaces::android::hardware::media::c2::i_component_store::ComponentTraits;
use rikka_android_interfaces::android::hardware::media::c2::i_component_store::component_traits::{
    Domain, Kind as Direction,
};
use rikka_android_interfaces::android::hardware::media::c2::{
    IComponentInterfaceProxy, IComponentInterfaceServer, IComponentServer, IComponentStore,
    IComponentStoreProxy, IComponentStoreServer, StructDescriptor,
};

use crate::component::{Component, Served};
use crate::failure::{not_ready, unknown};
use crate::graphics::{Images, Machine};
use crate::interface::{Interface, Settings};
use crate::kinds::{Kind, kind};
use crate::pool::{Manager, Pools};

pub(crate) const VERSION: i32 = 2;
const RANK: i32 = 128;

/// Finds the store with the software decoders, and waits until it is there.
type Software = Box<dyn Fn() -> Option<Binder> + Send + Sync>;

struct Store {
    machine: Arc<Machine>,
    images: Arc<dyn Images>,
    pools: Arc<Pools>,
    software: Software,
}

/// Makes the store. `software` finds the one with the software decoders, and
/// may wait for it.
pub fn store(
    software: impl Fn() -> Option<Binder> + Send + Sync + 'static,
    images: impl Images,
) -> Binder {
    Binder::new(IComponentStoreServer(Store {
        machine: Arc::default(),
        images: Arc::new(images),
        pools: Arc::default(),
        software: Box::new(software),
    }))
}

impl Store {
    fn software(&self) -> Result<IComponentStoreProxy> {
        let software = (self.software)();
        let software = software.ok_or_else(|| not_ready("no software decoders"))?;
        Ok(IComponentStoreProxy(software))
    }

    fn settings(&self, kind: &Kind) -> Result<Settings> {
        let software = self.software()?;
        let own = software.create_interface(&Some(kind.software.to_owned()))?;
        let own = IComponentInterfaceProxy(own.ok_or(Error::Parcel)?);
        let inner = own.get_configurable()?.ok_or(Error::Parcel)?;
        Ok(Settings::new(kind.name, inner))
    }
}

fn known(name: Option<String>) -> Result<&'static Kind> {
    let name = name.unwrap_or_default();
    kind(&name).ok_or_else(|| unknown(&name))
}

impl IComponentStore for Store {
    const INTERFACE_VERSION: i32 = VERSION;

    fn list_components(&self, _: Caller) -> Result<Vec<ComponentTraits>> {
        let traits = self.machine.kinds().map(|kind| ComponentTraits {
            name: Some(kind.name.to_owned()),
            domain: Domain::VIDEO,
            kind: Direction::DECODER,
            rank: RANK,
            media_type: Some(kind.media_type.to_owned()),
            aliases: Vec::new(),
        });
        Ok(traits.collect())
    }

    fn create_interface(&self, _: Caller, name: Option<String>) -> Result<Option<Binder>> {
        let settings = self.settings(known(name)?)?;
        let interface = IComponentInterfaceServer(Interface(settings));
        Ok(Some(Binder::new(interface)))
    }

    fn create_component(
        &self,
        _: Caller,
        name: Option<String>,
        listener: Option<Binder>,
        _: Option<Binder>,
    ) -> Result<Option<Binder>> {
        let kind = known(name)?;
        let component = Component::new(
            kind,
            self.settings(kind)?,
            listener.ok_or(Error::Parcel)?,
            Arc::clone(&self.machine),
            Arc::clone(&self.images),
            Arc::clone(&self.pools),
        )?;
        Ok(Some(Binder::new(IComponentServer(Served(component)))))
    }

    fn get_configurable(&self, _: Caller) -> Result<Option<Binder>> {
        self.software()?.get_configurable()
    }

    fn get_pool_client_manager(&self, _: Caller) -> Result<Option<Binder>> {
        let manager = Manager(Arc::downgrade(&self.pools));
        Ok(Some(Binder::new(IClientManagerServer(manager))))
    }

    fn get_struct_descriptors(
        &self,
        _: Caller,
        indices: Vec<i32>,
    ) -> Result<Vec<StructDescriptor>> {
        self.software()?.get_struct_descriptors(&indices)
    }
}
