use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use futures_util::StreamExt;
use rikka_bus::{Bus, Picture};
use rikka_test_bus::{PrivateBus, TIMEOUT};
use rikka_tray::{Icon, Item, Press, Pressed, PublishedItem, Publisher, Scroll, State, Tray};
use tokio::runtime::Runtime;

const KEY: u64 = 7;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";

fn picture(red: u8) -> Picture {
    Picture {
        width: 2,
        height: 1,
        pixels: Arc::from([red, 20, 30, 255, 0, 0, 0, 128]),
    }
}

fn launcher(red: u8) -> PublishedItem {
    PublishedItem {
        name: "xembed-1".to_owned(),
        title: "Launcher".to_owned(),
        picture: picture(red),
    }
}

fn wait_for<T>(runtime: &Runtime, tray: &Tray, ready: impl Fn(&State) -> Option<T>) -> T {
    wait_within(TIMEOUT, runtime, tray, ready)
}

fn wait_within<T>(
    patience: Duration,
    runtime: &Runtime,
    tray: &Tray,
    ready: impl Fn(&State) -> Option<T>,
) -> T {
    let mut changes = std::pin::pin!(tray.changes());
    if let Some(found) = ready(&tray.state()) {
        return found;
    }
    runtime.block_on(async {
        tokio::time::timeout(patience, async {
            while let Some(state) = changes.next().await {
                if let Some(found) = ready(&state) {
                    return found;
                }
            }
            panic!("tray state stream ended")
        })
        .await
        .expect("tray state should change in time")
    })
}

fn shown(runtime: &Runtime, tray: &Tray, red: u8) -> Item {
    wait_for(runtime, tray, |state| {
        state
            .items
            .iter()
            .find(|item| item.icon == Some(Icon::Pixels(picture(red))))
            .cloned()
    })
}

async fn wait_for_watcher(connection: &zbus::Connection) -> zbus::Result<()> {
    let bus = zbus::fdo::DBusProxy::new(connection).await?;
    let mut owners = bus
        .receive_name_owner_changed_with_args(&[(0, WATCHER)])
        .await?;
    if !bus.name_has_owner(WATCHER.try_into()?).await? {
        owners.next().await;
    }
    Ok(())
}

async fn register_and_answer_second_question_only() -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    wait_for_watcher(&connection).await?;
    let mut messages = zbus::MessageStream::from(&connection);
    let name = connection.unique_name().expect("the bus names everyone");
    connection
        .call_method(
            Some(WATCHER),
            "/StatusNotifierWatcher",
            Some(WATCHER),
            "RegisterStatusNotifierItem",
            &name.as_str(),
        )
        .await?;

    let mut questions = 0;
    while let Some(message) = messages.next().await {
        let message = message?;
        let header = message.header();
        if header.member().is_none_or(|member| member != "GetAll") {
            continue;
        }
        questions += 1;
        if questions == 1 {
            connection
                .emit_signal(
                    None::<&str>,
                    "/StatusNotifierItem",
                    "org.kde.StatusNotifierItem",
                    "NewIcon",
                    &(),
                )
                .await?;
            continue;
        }
        let properties = HashMap::from([("Id", zbus::Variant::new("late"))]);
        connection.reply(&header, &properties).await?;
    }
    Ok(())
}

#[test]
fn item_that_answers_late_is_shown() {
    let Some(_bus) = PrivateBus::start() else {
        return;
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("tokio runtime should build");
    let tray = Tray::start();
    std::thread::spawn(|| zbus::block_on(register_and_answer_second_question_only()));

    wait_within(TIMEOUT * 4, &runtime, &tray, |state| {
        state
            .items
            .iter()
            .any(|item| item.name == "late")
            .then_some(())
    });
}

#[test]
fn published_item_is_shown_pressed_updated_and_removed() {
    let Some(_bus) = PrivateBus::start() else {
        return;
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("tokio runtime should build");
    let tray = Tray::start();
    let (presses, pressed) = mpsc::channel();
    let publisher = Publisher::start(Bus::Session, move |press| {
        let _ = presses.send(press);
    })
    .expect("the publisher starts");

    publisher.show(KEY, launcher(10));
    let item = shown(&runtime, &tray, 10);
    assert_eq!(item.name, "xembed-1");
    assert_eq!(item.title, "Launcher");
    assert!(!item.has_menu());

    tray.activate(&item.id, (40, 2));
    tray.open_menu(&item, (41, 3));
    tray.scroll(&item.id, Scroll::Vertical(-1));
    for expected in [
        Press::Activate { at: (40, 2) },
        Press::ContextMenu { at: (41, 3) },
        Press::Scroll(Scroll::Vertical(-1)),
    ] {
        assert_eq!(
            pressed.recv_timeout(TIMEOUT),
            Ok(Pressed {
                key: KEY,
                press: expected
            })
        );
    }

    publisher.show(KEY, launcher(90));
    shown(&runtime, &tray, 90);

    publisher.remove(KEY);
    wait_for(&runtime, &tray, |state| state.is_empty().then_some(()));
}
