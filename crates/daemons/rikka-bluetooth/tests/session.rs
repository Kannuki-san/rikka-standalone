use std::pin::Pin;

use futures_util::{Stream, StreamExt};
use rikka_bluetooth::{Action, Bluetooth, Event, Question, Reply, Request, State};
use rikka_test_bus::{PrivateBus, TIMEOUT};
use rikka_test_objects::{FakeService, monitor};
use tokio::runtime::Runtime;
use zbus::{Connection, MessageStream, ObjectPath, Variant};

const SERVICE: &str = "org.bluez";
const ROOT: &str = "/";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const AGENT_MANAGER: &str = "org.bluez.AgentManager1";
const AGENT: &str = "org.bluez.Agent1";
const BLUEZ: &str = "/org/bluez";
const HCI0: &str = "/org/bluez/hci0";
const KEYBOARD: &str = "/org/bluez/hci0/dev_AA";
const HEADPHONES: &str = "/org/bluez/hci0/dev_BB";
const IN_PROGRESS: &str = "org.bluez.Error.InProgress";
const NAME_HAS_OWNER: &str = "NameHasOwner";
const ABSENCE_CHECK: &str =
    "type='method_call',interface='org.freedesktop.DBus',member='NameHasOwner',arg0='org.bluez'";

struct Bench {
    runtime: Runtime,
    bluetooth: Bluetooth,
    events: Pin<Box<dyn Stream<Item = Event> + Send>>,
}

impl Bench {
    fn start() -> Bench {
        Bench::of(Bluetooth::start())
    }

    fn of(bluetooth: Bluetooth) -> Bench {
        let events = Box::pin(bluetooth.events());
        Bench {
            runtime: Runtime::new().expect("a runtime"),
            bluetooth,
            events,
        }
    }

    fn wait_for(&self, ready: impl Fn(&State) -> bool) -> State {
        let mut changes = std::pin::pin!(self.bluetooth.changes());
        let now = self.bluetooth.state();
        if ready(&now) {
            return now;
        }
        self.runtime.block_on(async {
            tokio::time::timeout(TIMEOUT, async {
                while let Some(state) = changes.next().await {
                    if ready(&state) {
                        return state;
                    }
                }
                panic!("bluetooth state stream ended")
            })
            .await
            .expect("bluetooth state should change in time")
        })
    }

    fn until_called(&self, calls: &mut MessageStream, member: &str) -> String {
        self.runtime.block_on(async {
            tokio::time::timeout(TIMEOUT, async {
                while let Some(message) = calls.next().await {
                    let message = message.expect("the monitor should read the bus");
                    let header = message.header();
                    if header.member().map(|name| name.as_str()) == Some(member) {
                        return header
                            .sender()
                            .expect("calls name their sender")
                            .to_string();
                    }
                }
                panic!("bus monitor ended")
            })
            .await
            .expect("the call should be made in time")
        })
    }

    fn next_event(&mut self) -> Event {
        let Bench {
            runtime, events, ..
        } = self;
        runtime
            .block_on(async { tokio::time::timeout(TIMEOUT, events.next()).await })
            .expect("bluetooth should report in time")
            .expect("the event stream should stay open")
    }

    fn answer(&mut self, wanted: Action) -> Option<String> {
        let Bench {
            runtime, events, ..
        } = self;
        runtime.block_on(async {
            tokio::time::timeout(TIMEOUT, async {
                while let Some(event) = events.next().await {
                    if let Event::Answered { action, error, .. } = event
                        && action == wanted
                    {
                        return error;
                    }
                }
                panic!("bluetooth event stream ended")
            })
            .await
            .expect("bluetooth should answer in time")
        })
    }
}

fn bluez(powered: bool) -> FakeService {
    let bluez = FakeService::serve(SERVICE, ROOT);
    bluez.add(
        HCI0,
        ADAPTER,
        [
            ("Address", Variant::from("00:11:22:33:44:55")),
            ("Alias", Variant::from("rikka")),
            ("Powered", Variant::from(powered)),
            ("Discovering", Variant::from(false)),
        ],
    );
    for member in ["SetDiscoveryFilter", "StartDiscovery", "StopDiscovery"] {
        bluez.answer(HCI0, ADAPTER, member, ());
    }
    bluez
}

fn discovering(state: &State) -> bool {
    state.radio().is_some_and(|adapter| adapter.discovering)
}

#[test]
fn radio_appears_when_bluez_starts_after_the_monitor() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    bus.stand_in_for_system_bus();
    let mut checks = monitor(&[ABSENCE_CHECK]);
    let bench = Bench::start();
    bench.until_called(&mut checks, NAME_HAS_OWNER);

    let _bluez = bluez(true);
    bench.wait_for(State::is_on);
    assert_eq!(bench.bluetooth.unavailable(), None);
}

#[test]
fn pairing_question_outlives_another_device_connecting() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    bus.stand_in_for_system_bus();
    let bluez = bluez(true);
    bluez.add(BLUEZ, AGENT_MANAGER, []);
    for member in ["RegisterAgent", "RequestDefaultAgent"] {
        bluez.answer(BLUEZ, AGENT_MANAGER, member, ());
    }
    for device in [KEYBOARD, HEADPHONES] {
        let adapter = ObjectPath::try_from(HCI0).expect("the adapter path should be valid");
        bluez.add(device, DEVICE, [("Adapter", Variant::from(adapter))]);
        bluez.answer(device, DEVICE, "Connect", ());
    }
    let mut calls = monitor(&["type='method_call',member='RequestDefaultAgent'"]);
    let mut bench = Bench::of(Bluetooth::answering());
    let agent = bench.until_called(&mut calls, "RequestDefaultAgent");

    let caller = zbus::block_on(Connection::session()).expect("the bus should accept a client");
    let asking = std::thread::spawn(move || {
        let device = ObjectPath::try_from(KEYBOARD).expect("the device path should be valid");
        zbus::block_on(caller.call_method(
            Some(agent.as_str()),
            "/org/rikka/settings/bluetooth/agent",
            Some(AGENT),
            "RequestConfirmation",
            &(device, 123_456_u32),
        ))
        .map(drop)
    });
    let prompt = loop {
        if let Event::Asked(prompt) = bench.next_event() {
            break prompt;
        }
    };
    assert_eq!(prompt.question, Question::Confirm(123_456));

    let state = bench.wait_for(|state| state.snapshot.devices.len() == 2);
    let headphones = state
        .snapshot
        .devices
        .iter()
        .find(|device| device.id != prompt.device)
        .map(|device| device.id.clone())
        .expect("both devices should be listed");
    bench.bluetooth.connect(&headphones, true);
    loop {
        match bench.next_event() {
            Event::Answered {
                action: Action::Connect,
                error,
                ..
            } => {
                assert_eq!(error, None);
                break;
            }
            Event::Withdrew(_) => panic!("the pairing question should stay open"),
            _ => {}
        }
    }

    bench.bluetooth.answer(prompt.id, Reply::Yes);
    asking
        .join()
        .expect("the asking thread should end")
        .expect("the pairing should be confirmed");
}

#[test]
fn discovery_is_held_across_power_cycles_until_released() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    bus.stand_in_for_system_bus();
    let bluez = bluez(true);
    let starts = bluez.hear(HCI0, ADAPTER, "StartDiscovery");
    let stops = bluez.hear(HCI0, ADAPTER, "StopDiscovery");
    let mut bench = Bench::start();
    let radio = bench
        .wait_for(State::is_on)
        .radio()
        .map(|adapter| adapter.id.clone())
        .expect("the adapter should be listed");

    bench.bluetooth.send(Request::Scan(radio.clone(), true));
    assert_eq!(bench.answer(Action::Scan), None);
    starts.try_recv().expect("discovery should start");

    bluez.set(HCI0, ADAPTER, "Discovering", Variant::from(true));
    bench.wait_for(discovering);
    bluez.refuse(HCI0, ADAPTER, "StartDiscovery", IN_PROGRESS);
    bluez.set(HCI0, ADAPTER, "Discovering", Variant::from(false));
    let paused = bench.wait_for(|state| !discovering(state));
    starts
        .try_recv()
        .expect("a paused discovery should be confirmed");
    assert!(
        paused.error.is_none(),
        "a session already held is no refusal"
    );

    bluez.answer(HCI0, ADAPTER, "StartDiscovery", ());
    bluez.set(HCI0, ADAPTER, "Powered", Variant::from(false));
    bench.wait_for(|state| !state.is_on());
    assert!(
        starts.try_recv().is_err(),
        "an unpowered adapter discovers nothing"
    );
    bluez.set(HCI0, ADAPTER, "Powered", Variant::from(true));
    bench.wait_for(State::is_on);
    starts
        .try_recv()
        .expect("discovery should start again after powering on");

    bench.bluetooth.send(Request::Scan(radio, false));
    assert_eq!(bench.answer(Action::Scan), None);
    stops.try_recv().expect("discovery should stop");
    bluez.set(HCI0, ADAPTER, "Powered", Variant::from(false));
    bench.wait_for(|state| !state.is_on());
    bluez.set(HCI0, ADAPTER, "Powered", Variant::from(true));
    bench.wait_for(State::is_on);
    assert!(
        starts.try_recv().is_err(),
        "a released discovery stays stopped"
    );
}
