use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rikka_android_binder::{Caller, Error, Parcelable as _, Reader, Result, Writer};
use rikka_android_interfaces::android::net::IConnectivityManager;
use rikka_android_interfaces::android::os::IMessengerProxy;
use rikka_android_types::{
    LinkProperties, Message, Network, NetworkCapabilities, NetworkInfo, NetworkRequest,
};

use crate::System;
use crate::network_link::{Changes, Link};

const THREAD: &str = "rikka-android-network";
const TIMEOUT_THREAD: &str = "rikka-android-network-wish";

const AVAILABLE: i32 = 2;
const LOST: i32 = 4;
const UNAVAILABLE: i32 = 5;
const CAPABILITIES_CHANGED: i32 = 6;
const LINK_CHANGED: i32 = 7;
const BLOCKED_CHANGED: i32 = 11;

const WIFI: i32 = 1;
const ETHERNET: i32 = 9;
const WIFI_TRANSPORT: i64 = 1 << 1;
const ETHERNET_TRANSPORT: i64 = 1 << 3;
const NOTHING: i32 = -1;
/// Kilobits a second of a line nobody has measured.
const USUAL_SPEED: i32 = 100_000;
const NO_SIGNAL: i32 = i32::MIN;

/// Not metered, the internet, not restricted, trusted, not a private network,
/// validated, not roaming, in the foreground, not congested, not suspended, not
/// managed by a carrier and not limited in bandwidth.
const CAPABILITIES: i64 = 1 << 11
    | 1 << 12
    | 1 << 13
    | 1 << 14
    | 1 << 15
    | 1 << 16
    | 1 << 18
    | 1 << 19
    | 1 << 20
    | 1 << 21
    | 1 << 28
    | 1 << 37;
/// What a wish asks for when a program says nothing else.
const USUAL_WISH: i64 = 1 << 12 | 1 << 13 | 1 << 14 | 1 << 15 | 1 << 28 | 1 << 37;
const KINDS: [&str; 8] = [
    "NONE",
    "LISTEN",
    "TRACK_DEFAULT",
    "REQUEST",
    "BACKGROUND_REQUEST",
    "TRACK_SYSTEM_DEFAULT",
    "LISTEN_FOR_BEST",
    "RESERVATION",
];
const LISTEN: i32 = 1;

/// The one network there is, and who wants to hear of it.
#[derive(Debug, Default)]
pub(crate) struct Connectivity {
    link: Option<Link>,
    number: i32,
    wishes: Vec<Wish>,
}

#[derive(Clone, Debug)]
struct Wish {
    process: i32,
    messenger: IMessengerProxy,
    request: NetworkRequest,
    is_fulfilled: bool,
}

fn capabilities(link: &Link) -> NetworkCapabilities {
    NetworkCapabilities {
        capabilities: CAPABILITIES,
        transports: match link.is_wireless {
            true => WIFI_TRANSPORT,
            false => ETHERNET_TRANSPORT,
        },
        upload: USUAL_SPEED,
        download: USUAL_SPEED,
        signal: NO_SIGNAL,
        allowed_users: Some(Vec::new()),
        administrators: Some(Vec::new()),
        subscriptions: Some(Vec::new()),
        owner: NOTHING,
        requestor: NOTHING,
        ..NetworkCapabilities::default()
    }
}

impl Wish {
    fn fits(&self, link: &Link) -> bool {
        let (wanted, own) = (&self.request.capabilities, capabilities(link));
        wanted.capabilities & !own.capabilities == 0
            && wanted.forbidden & own.capabilities == 0
            && (wanted.transports == 0 || wanted.transports & own.transports != 0)
    }

    fn message(&self, what: i32) -> Message {
        let message = Message {
            what,
            ..Message::default()
        };
        message.with(&self.request)
    }

    fn tell(&self, message: &Message) {
        let told = self.messenger.send(|parcel| {
            parcel.optional(Some(message), |parcel, message| message.write(parcel));
        });
        if let Err(error) = told {
            tracing::debug!(%error, "app hears no more of the network");
        }
    }

    fn tell_available(&self, network: &Network, link: &Link) {
        let (capabilities, properties) = (capabilities(link), &link.properties);
        let about = |what| self.message(what).with(network);
        let messages = [
            about(AVAILABLE).with(&capabilities).with(properties),
            about(CAPABILITIES_CHANGED).with(&capabilities),
            about(LINK_CHANGED).with(properties),
            about(BLOCKED_CHANGED),
        ];
        messages.iter().for_each(|message| self.tell(message));
    }
}

impl Connectivity {
    pub(crate) fn network(&self) -> Option<Network> {
        self.link.as_ref().map(|_| Network {
            number: self.number,
            ..Network::default()
        })
    }

    fn is_current(&self, network: Option<&Network>) -> bool {
        self.link.is_some() && network.is_some_and(|network| network.number == self.number)
    }

    fn info(&self, kind: i32) -> NetworkInfo {
        let own = self.link.as_ref().filter(|link| kind_of(link) == kind);
        let (state, detail) = match own {
            Some(_) => ("CONNECTED", "CONNECTED"),
            None => ("DISCONNECTED", "DISCONNECTED"),
        };
        let text = |text: &str| Some(text.to_owned());
        NetworkInfo {
            kind,
            kind_name: text(if kind == WIFI { "WIFI" } else { "Ethernet" }),
            subkind_name: text(""),
            state: text(state),
            detailed_state: text(detail),
            is_available: own.is_some(),
            ..NetworkInfo::default()
        }
    }

    /// Takes in how the machine is connected now, and tells everybody.
    fn update(&mut self, link: Option<Link>) {
        if link == self.link {
            return;
        }
        let was_connected = self.link.is_some();
        let is_same = match (&self.link, &link) {
            (Some(before), Some(now)) => before.properties.interface == now.properties.interface,
            _ => false,
        };
        let before = self.network();
        self.link = link;
        if !is_same && self.link.is_some() {
            self.number = next_number(self.number);
        }
        let now = self.network();
        for wish in &mut self.wishes {
            if let (true, Some(before), false) = (wish.is_fulfilled, &before, is_same) {
                wish.is_fulfilled = false;
                wish.tell(&wish.message(LOST).with(before));
            }
            let (Some(network), Some(link)) = (&now, &self.link) else {
                continue;
            };
            if !wish.fits(link) {
                continue;
            }
            match wish.is_fulfilled {
                true => {
                    let message = wish
                        .message(LINK_CHANGED)
                        .with(network)
                        .with(&link.properties);
                    wish.tell(&message);
                }
                false => wish.tell_available(network, link),
            }
            wish.is_fulfilled = true;
        }
        tracing::debug!(
            was_connected,
            is_connected = now.is_some(),
            "network changed"
        );
    }

    pub(crate) fn forget_process(&mut self, process: i32) {
        self.wishes.retain(|wish| wish.process != process);
    }
}

fn next_number(number: i32) -> i32 {
    const FIRST: i32 = 100;
    const LAST: i32 = 65_000;
    match (FIRST..LAST).contains(&number) {
        true => number + 1,
        false => FIRST,
    }
}

fn kind_of(link: &Link) -> i32 {
    if link.is_wireless { WIFI } else { ETHERNET }
}

impl System {
    /// Follows how the machine is connected from now on.
    pub(crate) fn watch_network(self: &Arc<Self>) -> crate::Result<()> {
        let changes = Changes::watch()?;
        self.connectivity.lock().update(Link::current()?);
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                while let Ok(()) = changes.wait() {
                    let Some(system) = system.upgrade() else {
                        return;
                    };
                    match Link::current() {
                        Ok(link) => system.connectivity.lock().update(link),
                        Err(error) => tracing::warn!(%error, "failed to look at the network"),
                    }
                }
            })?;
        Ok(())
    }
}

pub(crate) struct ConnectivityService(pub(crate) Arc<System>);

impl ConnectivityService {
    fn wish(
        &self,
        caller: Caller,
        wanted: Option<NetworkCapabilities>,
        kind: i32,
        messenger: &mut Reader,
        legacy_kind: i32,
    ) -> Result<(NetworkRequest, bool)> {
        let messenger = IMessengerProxy(messenger.binder()?.ok_or(Error::Parcel)?);
        let request = NetworkRequest {
            capabilities: wanted.unwrap_or_else(|| NetworkCapabilities {
                capabilities: USUAL_WISH,
                signal: NO_SIGNAL,
                allowed_users: Some(Vec::new()),
                administrators: Some(Vec::new()),
                subscriptions: Some(Vec::new()),
                owner: NOTHING,
                requestor: NOTHING,
                ..NetworkCapabilities::default()
            }),
            legacy_kind,
            number: self.0.next_identity(),
            kind: KINDS.get(kind as usize).map(|kind| (*kind).to_owned()),
        };
        let mut connectivity = self.0.connectivity.lock();
        let mut wish = Wish {
            process: caller.process,
            messenger,
            request: request.clone(),
            is_fulfilled: false,
        };
        if let (Some(network), Some(link)) = (connectivity.network(), &connectivity.link)
            && wish.fits(link)
        {
            wish.tell_available(&network, link);
            wish.is_fulfilled = true;
        }
        let is_fulfilled = wish.is_fulfilled;
        connectivity.wishes.push(wish);
        Ok((request, is_fulfilled))
    }

    /// Gives a wish up if no network has come by then.
    fn give_up_after(&self, number: i32, patience: Duration) -> Result<()> {
        let system = Arc::clone(&self.0);
        thread::Builder::new()
            .name(TIMEOUT_THREAD.to_owned())
            .spawn(move || {
                thread::sleep(patience);
                let mut connectivity = system.connectivity.lock();
                let place = connectivity
                    .wishes
                    .iter()
                    .position(|wish| wish.request.number == number && !wish.is_fulfilled);
                if let Some(place) = place {
                    let wish = connectivity.wishes.remove(place);
                    wish.tell(&wish.message(UNAVAILABLE));
                }
            })?;
        Ok(())
    }
}

impl IConnectivityManager for ConnectivityService {
    fn get_active_network(&self, _: Caller) -> Result<Option<Network>> {
        Ok(self.0.connectivity.lock().network())
    }

    fn get_active_network_info(&self, _: Caller) -> Result<Option<NetworkInfo>> {
        let connectivity = self.0.connectivity.lock();
        Ok(connectivity
            .link
            .as_ref()
            .map(|link| connectivity.info(kind_of(link))))
    }

    fn get_network_info(&self, _: Caller, kind: i32) -> Result<Option<NetworkInfo>> {
        let is_known = [WIFI, ETHERNET].contains(&kind);
        Ok(is_known.then(|| self.0.connectivity.lock().info(kind)))
    }

    fn get_network_info_for_uid(
        &self,
        caller: Caller,
        network: Option<Network>,
        _: i32,
        _: bool,
    ) -> Result<Option<NetworkInfo>> {
        let is_current = self.0.connectivity.lock().is_current(network.as_ref());
        if is_current {
            self.get_active_network_info(caller)
        } else {
            Ok(None)
        }
    }

    fn get_all_network_info(&self, _: Caller) -> Result<Vec<NetworkInfo>> {
        let connectivity = self.0.connectivity.lock();
        Ok([WIFI, ETHERNET].map(|kind| connectivity.info(kind)).into())
    }

    fn get_network_for_type(&self, _: Caller, kind: i32) -> Result<Option<Network>> {
        let connectivity = self.0.connectivity.lock();
        let is_own = connectivity
            .link
            .as_ref()
            .is_some_and(|link| kind_of(link) == kind);
        Ok(connectivity.network().filter(|_| is_own))
    }

    fn get_all_networks(&self, _: Caller) -> Result<Vec<Network>> {
        Ok(self.0.connectivity.lock().network().into_iter().collect())
    }

    fn is_network_supported(&self, _: Caller, kind: i32) -> Result<bool> {
        Ok([WIFI, ETHERNET].contains(&kind))
    }

    fn get_active_link_properties(&self, _: Caller) -> Result<Option<LinkProperties>> {
        let connectivity = self.0.connectivity.lock();
        Ok(connectivity
            .link
            .as_ref()
            .map(|link| link.properties.clone()))
    }

    fn get_link_properties(
        &self,
        _: Caller,
        network: Option<Network>,
    ) -> Result<Option<LinkProperties>> {
        let connectivity = self.0.connectivity.lock();
        let link = connectivity.link.as_ref();
        let link = link.filter(|_| connectivity.is_current(network.as_ref()));
        Ok(link.map(|link| link.properties.clone()))
    }

    fn get_network_capabilities(
        &self,
        _: Caller,
        network: Option<Network>,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<Option<NetworkCapabilities>> {
        let connectivity = self.0.connectivity.lock();
        let link = connectivity.link.as_ref();
        Ok(link
            .filter(|_| connectivity.is_current(network.as_ref()))
            .map(capabilities))
    }

    fn request_network(
        &self,
        caller: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let _user = data.i32()?;
        let wanted = data.optional(NetworkCapabilities::read)?;
        let kind = data.i32()?;
        let has_messenger = data.bool()?;
        if !has_messenger {
            return Err(Error::Parcel);
        }
        let start = data.position();
        let _messenger = data.binder()?;
        let patience = data.i32()?;
        let _token = data.binder()?;
        let legacy_kind = data.i32()?;
        data.seek(start)?;
        let (request, is_fulfilled) = self.wish(caller, wanted, kind, data, legacy_kind)?;
        if patience > 0 && !is_fulfilled {
            self.give_up_after(request.number, Duration::from_millis(patience as u64))?;
        }
        answer.optional(Some(&request), |answer, request| request.write(answer));
        Ok(())
    }

    fn listen_for_network(
        &self,
        caller: Caller,
        data: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let wanted = data.optional(NetworkCapabilities::read)?;
        if !data.bool()? {
            return Err(Error::Parcel);
        }
        let (request, _) = self.wish(caller, wanted, LISTEN, data, NOTHING)?;
        answer.optional(Some(&request), |answer, request| request.write(answer));
        Ok(())
    }

    fn release_network_request(&self, _: Caller, request: Option<NetworkRequest>) -> Result<()> {
        if let Some(request) = request {
            let mut connectivity = self.0.connectivity.lock();
            connectivity
                .wishes
                .retain(|wish| wish.request.number != request.number);
        }
        Ok(())
    }

    fn get_restrict_background_status_by_caller(&self, _: Caller) -> Result<i32> {
        const NOT_RESTRICTED: i32 = 1;
        Ok(NOT_RESTRICTED)
    }
}
