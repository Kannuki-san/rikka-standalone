use rikka_compositor::{Extent, Injected, Snapshot};
use rikka_seam::Request;
use rikka_session::workspaces::{CAPABILITY, SHOW, STATE, State};
use rikka_wayland_client::ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1};
use rikka_wayland_client::ext_workspace_handle_v1::{
    self, ExtWorkspaceHandleV1, WorkspaceCapabilities,
};
use rikka_wayland_client::ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1};
use rikka_wayland_client::wl_compositor::WlCompositor;
use rikka_wayland_client::wl_output::{self, WlOutput};
use rikka_wayland_client::zwlr_layer_shell_v1::Layer;
use rikka_wayland_client::zwlr_layer_surface_v1::Anchor;

use crate::common::input::SUPER;
use crate::common::{Client, Harness, PATIENCE, Toplevel, mapped, shows};

const EXTENT: Extent = Extent {
    width: 320,
    height: 240,
};

const BAR_HEIGHT: i32 = 16;

const WALLPAPER: [u8; 4] = [0, 255, 0, 255];
const BAR: [u8; 4] = [255, 0, 0, 255];
const GAME: [u8; 4] = [0, 0, 255, 255];
const BAR_MARK: [u8; 4] = [255, 255, 255, 255];
const SHOWN_WALLPAPER: [u8; 4] = [0, 255, 0, 255];
const SHOWN_BAR: [u8; 4] = [0, 0, 255, 255];
const SHOWN_GAME: [u8; 4] = [255, 0, 0, 255];
const OTHER_GAME: [u8; 4] = [255, 255, 0, 255];
const SHOWN_OTHER_GAME: [u8; 4] = [0, 255, 255, 255];

const LEFT: (u32, u32) = (40, 120);
const MIDDLE: (u32, u32) = (160, 120);
const RIGHT: (u32, u32) = (300, 120);
const ON_BAR_MARK: (u32, u32) = (24, 8);
const BAR_START: (u32, u32) = (40, 8);
const BAR_END: (u32, u32) = (300, 8);

#[derive(Debug, Default)]
struct Listed {
    groups: Vec<Group>,
    workspaces: Vec<Workspace>,
    done: usize,
}

#[derive(Debug)]
struct Group {
    handle: ExtWorkspaceGroupHandleV1,
    outputs: Vec<WlOutput>,
    members: Vec<ExtWorkspaceHandleV1>,
    removed: bool,
}

#[derive(Debug)]
struct Workspace {
    handle: ExtWorkspaceHandleV1,
    name: String,
    coordinates: Vec<u32>,
    active: bool,
    capabilities: WorkspaceCapabilities,
    removed: bool,
}

impl Listed {
    fn workspace(&mut self, handle: &ExtWorkspaceHandleV1) -> Option<&mut Workspace> {
        self.workspaces
            .iter_mut()
            .find(|workspace| workspace.handle == *handle)
    }

    fn group(&mut self, handle: &ExtWorkspaceGroupHandleV1) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| group.handle == *handle)
    }

    fn active(&self) -> Vec<&str> {
        self.workspaces
            .iter()
            .filter(|workspace| workspace.active && !workspace.removed)
            .map(|workspace| workspace.name.as_str())
            .collect()
    }

    fn named(&self, name: &str) -> &ExtWorkspaceHandleV1 {
        &self
            .workspaces
            .iter()
            .find(|workspace| workspace.name == name)
            .expect("workspace listed")
            .handle
    }
}

fn on_wl_output(_: &mut Listed, _: WlOutput, _: wl_output::Event) {}

fn on_ext_workspace_manager_v1(
    listed: &mut Listed,
    _: ExtWorkspaceManagerV1,
    event: ext_workspace_manager_v1::Event,
) {
    match event {
        ext_workspace_manager_v1::Event::WorkspaceGroup { workspace_group } => {
            listed.groups.push(Group {
                handle: workspace_group,
                outputs: Vec::new(),
                members: Vec::new(),
                removed: false,
            });
        }
        ext_workspace_manager_v1::Event::Workspace { workspace } => {
            listed.workspaces.push(Workspace {
                handle: workspace,
                name: String::new(),
                coordinates: Vec::new(),
                active: false,
                capabilities: WorkspaceCapabilities::empty(),
                removed: false,
            });
        }
        ext_workspace_manager_v1::Event::Done => listed.done += 1,
        _ => {}
    }
}

fn on_ext_workspace_group_handle_v1(
    listed: &mut Listed,
    handle: ExtWorkspaceGroupHandleV1,
    event: ext_workspace_group_handle_v1::Event,
) {
    let Some(group) = listed.group(&handle) else {
        return;
    };
    match event {
        ext_workspace_group_handle_v1::Event::OutputEnter { output } => {
            group.outputs.push(output);
        }
        ext_workspace_group_handle_v1::Event::WorkspaceEnter { workspace } => {
            group.members.push(workspace);
        }
        ext_workspace_group_handle_v1::Event::WorkspaceLeave { workspace } => {
            group.members.retain(|member| *member != workspace);
        }
        ext_workspace_group_handle_v1::Event::Removed => group.removed = true,
        _ => {}
    }
}

fn on_ext_workspace_handle_v1(
    listed: &mut Listed,
    handle: ExtWorkspaceHandleV1,
    event: ext_workspace_handle_v1::Event,
) {
    let Some(workspace) = listed.workspace(&handle) else {
        return;
    };
    match event {
        ext_workspace_handle_v1::Event::Name { name } => workspace.name = name,
        ext_workspace_handle_v1::Event::Coordinates { coordinates } => {
            workspace.coordinates = coordinates
                .as_chunks::<4>()
                .0
                .iter()
                .map(|bytes| u32::from_ne_bytes(*bytes))
                .collect();
        }
        ext_workspace_handle_v1::Event::State { state } => {
            workspace.active = state.contains(ext_workspace_handle_v1::State::ACTIVE);
        }
        ext_workspace_handle_v1::Event::Capabilities { capabilities } => {
            workspace.capabilities = capabilities
        }
        ext_workspace_handle_v1::Event::Removed => workspace.removed = true,
        _ => {}
    }
}

fn lister(harness: &Harness) -> rikka_test_display::Client<Listed> {
    rikka_test_display::Client::connect_to(harness.socket(), |queue| {
        queue.on::<WlOutput>(on_wl_output);
        queue.on::<ExtWorkspaceManagerV1>(on_ext_workspace_manager_v1);
        queue.on::<ExtWorkspaceGroupHandleV1>(on_ext_workspace_group_handle_v1);
        queue.on::<ExtWorkspaceHandleV1>(on_ext_workspace_handle_v1);
    })
    .with_patience(PATIENCE)
}

fn showing(harness: &Harness) -> usize {
    let state: State = harness.ask(Request::new(CAPABILITY, STATE));
    state.displays[0].showing
}

fn show(harness: &Harness, number: usize) {
    let _: () = harness
        .ask(Request::new(CAPABILITY, SHOW).encode(&serde_json::json!({ "number": number })));
}

fn showing_at(snapshot: &Snapshot, at: (u32, u32), expected: [u8; 4]) -> bool {
    shows(snapshot, at.0, at.1, expected)
}

fn dressed(client: &mut Client) {
    let (width, height) = (EXTENT.width as i32, EXTENT.height as i32);
    let (wallpaper, _) = client.layer_on(Layer::Background, 1, Anchor::all(), (0, 0), -1);
    let wallpaper_pixels = client.pixels(width, height, 1);
    wallpaper_pixels.fill(0..height, WALLPAPER);
    client.show(&wallpaper, &wallpaper_pixels);
    let (bar, _) = client.layer(
        2,
        Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
        (0, BAR_HEIGHT as u32),
        BAR_HEIGHT,
    );
    let bar_pixels = client.pixels(width, BAR_HEIGHT, 2);
    bar_pixels.fill(0..BAR_HEIGHT, BAR);
    bar_pixels.paint(0..BAR_HEIGHT, 20..28, |_, _| BAR_MARK);
    client.show(&bar, &bar_pixels);
}

fn fullscreen_game(client: &mut Client, tag: u32, height: i32, colour: [u8; 4]) -> Toplevel {
    let compositor: WlCompositor = client.global(6);
    let display = (EXTENT.width as i32, EXTENT.height as i32);
    let game = client.toplevel(tag);
    game.toplevel.set_fullscreen(None);
    client.until("fullscreen configure", |recorded| {
        recorded
            .shell
            .last_configure(tag)
            .is_some_and(|configured| (configured.width, configured.height) == display)
    });
    client.ack(&game.xdg, tag);
    let opaque = compositor.create_region();
    opaque.add(0, 0, display.0, height);
    game.surface.set_opaque_region(Some(&opaque));
    let pixels = client.pixels(display.0, height, tag);
    pixels.fill(0..height, colour);
    client.show(&game.surface, &pixels);
    game
}

fn desktop_rests(harness: &Harness) {
    harness.frame_where(|snapshot| {
        showing_at(snapshot, LEFT, SHOWN_WALLPAPER)
            && showing_at(snapshot, RIGHT, SHOWN_WALLPAPER)
            && showing_at(snapshot, BAR_START, SHOWN_BAR)
            && showing_at(snapshot, BAR_END, SHOWN_BAR)
    });
}

fn game_rests(harness: &Harness, colour: [u8; 4]) {
    harness.frame_where(move |snapshot| {
        showing_at(snapshot, LEFT, colour)
            && showing_at(snapshot, BAR_START, colour)
            && showing_at(snapshot, BAR_END, colour)
    });
}

#[test]
fn bar_slides_with_the_workspace_beside_a_fullscreen_window() {
    let harness = Harness::full(EXTENT, &[]);
    let mut client = harness.client();
    dressed(&mut client);
    show(&harness, 2);
    let _game = fullscreen_game(&mut client, 3, EXTENT.height as i32, GAME);
    game_rests(&harness, SHOWN_GAME);

    let halfway = |snapshot: &Snapshot| {
        showing_at(snapshot, RIGHT, SHOWN_GAME) && !showing_at(snapshot, MIDDLE, SHOWN_GAME)
    };
    for (number, moving) in [(1, "back in"), (2, "out")] {
        show(&harness, number);
        let sliding = harness.frame_where(halfway);
        assert!(
            showing_at(&sliding, LEFT, SHOWN_WALLPAPER),
            "wallpaper shows beside the fullscreen window as the bar slides {moving}: {:?}",
            sliding.pixel(LEFT.0, LEFT.1)
        );
        assert!(
            showing_at(&sliding, BAR_START, SHOWN_BAR),
            "bar slides {moving} with its workspace: {:?}",
            sliding.pixel(BAR_START.0, BAR_START.1)
        );
        assert!(
            showing_at(&sliding, BAR_END, SHOWN_GAME),
            "bar never covers the fullscreen window as it slides {moving}: {:?}",
            sliding.pixel(BAR_END.0, BAR_END.1)
        );
        match number {
            1 => desktop_rests(&harness),
            _ => game_rests(&harness, SHOWN_GAME),
        }
    }
}

#[test]
fn bar_stays_away_between_fullscreen_workspaces() {
    let harness = Harness::full(EXTENT, &[]);
    let mut client = harness.client();
    dressed(&mut client);
    show(&harness, 2);
    let _game = fullscreen_game(&mut client, 3, EXTENT.height as i32, GAME);
    game_rests(&harness, SHOWN_GAME);
    show(&harness, 3);
    let _other = fullscreen_game(&mut client, 4, EXTENT.height as i32, OTHER_GAME);
    game_rests(&harness, SHOWN_OTHER_GAME);

    show(&harness, 2);
    let sliding = harness.frame_where(|snapshot| {
        showing_at(snapshot, LEFT, SHOWN_GAME) && showing_at(snapshot, RIGHT, SHOWN_OTHER_GAME)
    });
    assert!(
        showing_at(&sliding, BAR_START, SHOWN_GAME)
            && showing_at(&sliding, BAR_END, SHOWN_OTHER_GAME),
        "no bar between fullscreen windows: {:?}, {:?}",
        sliding.pixel(BAR_START.0, BAR_START.1),
        sliding.pixel(BAR_END.0, BAR_END.1)
    );
    game_rests(&harness, SHOWN_GAME);
}

#[test]
fn bar_stays_put_when_a_fullscreen_workspace_is_skipped() {
    const KEY_2: u32 = 3;
    const KEY_3: u32 = 4;
    let harness = Harness::full(EXTENT, &[]);
    let mut client = harness.client();
    dressed(&mut client);
    show(&harness, 2);
    let _game = fullscreen_game(&mut client, 3, EXTENT.height as i32, GAME);
    game_rests(&harness, SHOWN_GAME);
    show(&harness, 3);
    let _wide = mapped(&mut client, 4, (150, 60), OTHER_GAME);
    harness.frame_where(|snapshot| showing_at(snapshot, MIDDLE, SHOWN_OTHER_GAME));
    show(&harness, 1);
    desktop_rests(&harness);

    let strokes = [
        (SUPER, true),
        (KEY_2, true),
        (KEY_2, false),
        (KEY_3, true),
        (KEY_3, false),
        (SUPER, false),
    ];
    harness.inject(&strokes.map(|(code, pressed)| Injected::Key { code, pressed }));

    let sliding = harness.frame_where(|snapshot| showing_at(snapshot, RIGHT, SHOWN_OTHER_GAME));
    assert!(
        showing_at(&sliding, ON_BAR_MARK, BAR_MARK),
        "bar stays where it was shown: {:?}",
        sliding.pixel(ON_BAR_MARK.0, ON_BAR_MARK.1)
    );
}

#[test]
fn bar_leaves_a_fullscreen_window_drawn_short_of_the_display() {
    let harness = Harness::full(EXTENT, &[]);
    let mut client = harness.client();
    dressed(&mut client);
    show(&harness, 2);
    let _game = fullscreen_game(&mut client, 3, EXTENT.height as i32 - 1, GAME);
    game_rests(&harness, SHOWN_GAME);
    show(&harness, 1);
    desktop_rests(&harness);

    show(&harness, 2);

    game_rests(&harness, SHOWN_GAME);
}

#[test]
fn bar_stays_away_while_a_small_window_is_over_a_fullscreen_one() {
    const ON_CHAT: (u32, u32) = (110, 126);
    let harness = Harness::full(EXTENT, &[]);
    let mut client = harness.client();
    dressed(&mut client);
    show(&harness, 2);
    let _game = fullscreen_game(&mut client, 3, EXTENT.height as i32, GAME);
    let _chat = mapped(&mut client, 4, (60, 60), OTHER_GAME);
    harness.frame_where(|snapshot| showing_at(snapshot, ON_CHAT, SHOWN_OTHER_GAME));
    show(&harness, 1);
    desktop_rests(&harness);

    show(&harness, 2);

    game_rests(&harness, SHOWN_GAME);
}

#[test]
fn workspace_activation_updates_active_state() {
    let harness = Harness::full(EXTENT, &[]);
    let mut lister = lister(&harness);
    let manager: ExtWorkspaceManagerV1 = lister.global(1);
    lister.until("first workspace list", |listed| listed.done > 0);

    lister.received.named("3").activate();
    manager.commit();
    lister.until("workspace 3 active", |listed| listed.active() == ["3"]);
    assert_eq!(showing(&harness), 3);

    lister.received.named("7").deactivate();
    lister.received.named("7").remove();
    manager.commit();
    lister.roundtrip();
    assert_eq!(lister.received.active(), ["3"]);

    show(&harness, 5);
    lister.until("workspace 5 active", |listed| listed.active() == ["5"]);
}
