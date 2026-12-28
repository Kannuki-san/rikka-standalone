use std::sync::Arc;

use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_kernel::subsystem::ObjectRef;
use rikka_nt_shared::Mutex;

const STATION_KIND: &str = "WindowStation";
const DESKTOP_KIND: &str = "Desktop";
const FIRST_STATION: &str = "WinSta0";
const FIRST_DESKTOP: &str = "Default";
const ALL_STATION_RIGHTS: u32 = 0xf_037f;
const ALL_DESKTOP_RIGHTS: u32 = 0xf_01ff;

#[derive(Debug)]
pub(crate) struct Desktop {
    pub(crate) name: String,
}

#[derive(Debug)]
pub(crate) struct Station {
    pub(crate) name: String,
    desktops: Mutex<Vec<Arc<Desktop>>>,
}

#[derive(Clone, Debug)]
pub(crate) enum Place {
    Station(Arc<Station>),
    Desktop(Arc<Desktop>),
}

impl Place {
    pub(crate) fn of_handle(handle: Handle) -> Option<Self> {
        let object = ObjectRef::from_handle(handle).ok()?;
        let station = object.downcast::<Station>().map(Self::Station);
        station.or_else(|| object.downcast::<Desktop>().map(Self::Desktop))
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Station(station) => &station.name,
            Self::Desktop(desktop) => &desktop.name,
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Station(_) => STATION_KIND,
            Self::Desktop(_) => DESKTOP_KIND,
        }
    }
}

fn find<T>(all: &[Arc<T>], name: &str, name_of: impl Fn(&T) -> &str) -> Option<Arc<T>> {
    let found = all
        .iter()
        .find(|known| name_of(known).eq_ignore_ascii_case(name));
    found.cloned()
}

impl Station {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            desktops: Mutex::default(),
        }
    }

    pub(crate) fn desktop(&self, name: &str, may_make: bool) -> Result<Arc<Desktop>, NtStatus> {
        let mut desktops = self.desktops.lock();
        if let Some(desktop) = find(&desktops, name, |desktop| &desktop.name) {
            return Ok(desktop);
        }
        if !may_make || name.is_empty() {
            return Err(NtStatus::OBJECT_NAME_NOT_FOUND);
        }
        let name = name.to_owned();
        let desktop = Arc::new(Desktop { name });
        desktops.push(desktop.clone());
        Ok(desktop)
    }

    pub(crate) fn desktop_names(&self) -> Vec<String> {
        let desktops = self.desktops.lock();
        desktops
            .iter()
            .map(|desktop| desktop.name.clone())
            .collect()
    }
}

#[derive(Debug)]
pub(crate) struct Stations {
    all: Mutex<Vec<Arc<Station>>>,
    first: Arc<Station>,
    first_desktop: Arc<Desktop>,
}

impl Stations {
    pub(crate) fn new() -> Self {
        let first = Arc::new(Station::new(FIRST_STATION));
        let first_desktop = Arc::new(Desktop {
            name: FIRST_DESKTOP.to_owned(),
        });
        first.desktops.lock().push(first_desktop.clone());
        Self {
            all: Mutex::new(vec![first.clone()]),
            first,
            first_desktop,
        }
    }

    pub(crate) fn first(&self) -> Arc<Station> {
        self.first.clone()
    }

    pub(crate) fn first_desktop(&self) -> Arc<Desktop> {
        self.first_desktop.clone()
    }

    pub(crate) fn station(&self, name: &str, may_make: bool) -> Result<Arc<Station>, NtStatus> {
        let mut all = self.all.lock();
        if let Some(station) = find(&all, name, |station| &station.name) {
            return Ok(station);
        }
        if !may_make {
            return Err(NtStatus::OBJECT_NAME_NOT_FOUND);
        }
        let station = Arc::new(match name {
            "" => Station::new(&format!("Service-0x0-{:x}$", all.len())),
            name => Station::new(name),
        });
        all.push(station.clone());
        Ok(station)
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let all = self.all.lock();
        all.iter().map(|station| station.name.clone()).collect()
    }
}

pub(crate) fn open_station(station: Arc<Station>) -> Handle {
    ObjectRef::new(STATION_KIND, station).open(ALL_STATION_RIGHTS)
}

pub(crate) fn open_desktop(desktop: Arc<Desktop>) -> Handle {
    ObjectRef::new(DESKTOP_KIND, desktop).open(ALL_DESKTOP_RIGHTS)
}
