use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ade_browser::{Browser, Engine};
use ade_stage::{AgentApp, AgentProgram, Embedding, HostedApps, Installed, OpenedApp, Stage};
use ade_tools::Machine as _;
use rikka_assist::{Effect, Kit, KitTool, Params, Prepared, ToolRegistration};
use rikka_embed::Embed;
use rikka_file_edit::History;
use rikka_picture::SharedGpu;
use rikka_tool::{Function, Schema, Tool, Value};
use serde_json::json;

const PATIENCE: Duration = Duration::from_secs(20);
const APP: &str = "ADE_STAGE_TEST_APP";
const APP_TEST: &str = "an_app_offers_its_tools";
const TITLE: &str = "Sketch";
const DOCUMENT: &str = "+++\nname = \"Draw\"\n\n[params]\nshape = \"What to draw\"\n+++\n\nDraws.";

static TOOLS: [KitTool; 1] = [KitTool {
    stem: "draw",
    document: DOCUMENT,
    gist: &["shape"],
    effect: Effect::Additive,
}];

static KIT: Kit = Kit::new("Sketch")
    .about("Sketches")
    .instructions("Draw one shape at a time.")
    .tools(&TOOLS)
    .declarations(declarations);

fn declarations(prepared: &Prepared) -> rikka_assist::Result<Vec<Tool>> {
    prepared.declare(&[()], |()| Params::new().needed("shape", Schema::string()))
}

#[test]
fn an_app_offers_its_tools() {
    if std::env::var_os(APP).is_none() {
        return;
    }
    let _life = UnixStream::connect(LIFE);
    let screen = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").expect("a screen"));
    let declared = KIT.declared().expect("the kit declares its tools");
    let seat: Arc<OnceLock<ToolRegistration>> = Arc::default();
    let seated = Arc::clone(&seat);
    let drawing = Function::new(declared[0].clone(), move |input: Value| {
        let on = screen.exists();
        put_in_place(input["shape"].as_str().unwrap_or_default());
        if let (Some(seat), Some(shape)) = (seated.get(), input["shape"].as_str()) {
            seat.point(shape);
        }
        async move { Ok::<_, String>(format!("drew {}, on a screen: {on}", input["shape"])) }
    });
    let registered = ToolRegistration::register(
        KIT.offering(TITLE).expect("the kit prepares"),
        "Untitled",
        vec![drawing],
    )
    .expect("the tools are offered");
    seat.set(registered).expect("the app is seated once");
    loop {
        std::thread::park();
    }
}

const WORK: &str = ".rikka/works/sketch.txt";

/// A socket an app stays connected to for as long as it runs.
const LIFE: &str = "life";

/// Writes the way apps do: another file in the place of the last.
fn put_in_place(drawn: &str) {
    let work = Path::new(WORK);
    fs::create_dir_all(work.parent().expect("a folder")).expect("the works");
    fs::write("fresh.txt", drawn).expect("written");
    fs::rename("fresh.txt", work).expect("put in place");
}

fn installed(folder: &Path) -> Installed {
    let program = folder.join("sketch");
    let tests = std::env::current_exe().expect("the test binary");
    let script = format!(
        "#!/bin/sh\n{APP}=1 exec '{}' {APP_TEST} --exact --nocapture\n",
        tests.display()
    );
    fs::write(&program, script).expect("the app is written");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the app is runnable");
    Installed::new([AgentApp::new(
        program,
        KIT.manifest(TITLE).expect("the kit prepares"),
    )])
}

fn stage(folder: &Path) -> Stage {
    let embedding = Embedding::new(|| {
        Embed::builder().gpu(SharedGpu {
            primary_node: None,
            render_node: None,
            texture_formats: Vec::new(),
        })
    });
    let engine = Engine::new(None, None, Duration::ZERO, |builder, preferences| {
        builder.preferences(preferences)
    })
    .expect("the browser is set up");
    Stage::new(Browser::new(engine), installed(folder), embedding, folder)
}

async fn draw(stage: &Stage, shape: &str) -> String {
    let kit = stage
        .toolkit_sets()
        .iter()
        .flat_map(|set| set.kits().to_vec())
        .find(|kit| kit.name() == KIT.name())
        .expect("the app is on the shelf");
    kit.functions()[0]
        .call(json!({ "shape": shape }))
        .await
        .expect("the app answers")
        .text()
        .to_owned()
}

fn watched(apps: &HostedApps) -> Receiver<Vec<OpenedApp>> {
    let (changed, changes) = channel();
    let watching = apps.clone();
    apps.watch(move || {
        let _ = changed.send(watching.opened());
    });
    changes
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_opens_with_its_first_call_and_again_after_it_was_closed() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let stage = stage(folder.path());
    let changes = watched(stage.apps());
    assert!(!stage.is_open(), "knowing an app opens nothing");

    assert_eq!(
        draw(&stage, "a cat").await,
        "drew \"a cat\", on a screen: true"
    );
    assert_eq!(
        draw(&stage, "a dog").await,
        "drew \"a dog\", on a screen: true"
    );
    let opened = stage.apps().opened();
    assert_eq!(opened.len(), 1, "one app serves every call");
    assert_eq!(opened[0].title, TITLE);

    stage.apps().close(opened[0].id);
    let gone =
        std::iter::from_fn(|| changes.recv_timeout(PATIENCE).ok()).any(|opened| opened.is_empty());
    assert!(gone, "the closed app leaves");

    draw(&stage, "a bird").await;
    let again = stage.apps().opened();
    assert_ne!(again[0].id, opened[0].id);
}

#[tokio::test(flavor = "multi_thread")]
async fn conversations_do_not_share_an_app() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let stage = stage(folder.path());
    draw(&stage, "a cat").await;
    let isolated = stage.isolated();
    let other = Stage::of(&*isolated).expect("a stage beside this one");
    assert!(!other.is_open());
    draw(other, "a dog").await;
    assert_ne!(
        other.apps().opened()[0].embed,
        stage.apps().opened()[0].embed
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_pointed_at_in_an_app_reaches_the_conversation() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let stage = stage(folder.path());
    let (pointed, places) = channel();
    stage.apps().watch_pointing(move |place| {
        let _ = pointed.send(place);
    });
    draw(&stage, "a cat").await;
    assert_eq!(places.recv_timeout(PATIENCE).as_deref(), Ok("a cat"));
    draw(&stage, "a dog").await;
    assert_eq!(places.recv_timeout(PATIENCE).as_deref(), Ok("a dog"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_confined_conversation_gets_only_programs_that_keep_to_its_folder() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let installed = installed(folder.path());
    let program = installed.apps()[0].clone();
    let manifest = || KIT.manifest(TITLE).expect("the kit prepares");
    let confinable = AgentProgram::new(folder.path().join("sketch")).confined_by("--confined");
    let confined = |installed: Installed| {
        let embedding = Embedding::new(Embed::builder);
        Stage::confined(installed, embedding, folder.path())
    };
    let kits = |stage: &Stage| -> usize {
        let sets = stage.toolkit_sets();
        sets.iter().map(|set| set.kits().len()).sum()
    };

    let without = confined(Installed::new([program]));
    assert_eq!(kits(&without), 0);
    let with = confined(Installed::new([AgentApp::new(confinable, manifest())]));
    assert_eq!(kits(&with), 1);
    assert!(with.enter().is_none(), "commands stay outside");
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_puts_the_files_of_an_app_back() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let kept = tempfile::tempdir().expect("a folder for the history");
    let stage = stage(folder.path());
    let history = History::open(kept.path());
    stage.keep_files_in(history.clone());
    let work = folder.path().join(WORK);

    history.set_checkpoint(1);
    draw(&stage, "a cat").await;
    draw(&stage, "a bigger cat").await;
    history.set_checkpoint(2);
    draw(&stage, "a dog").await;
    draw(&stage, "a horse").await;
    assert_eq!(fs::read_to_string(&work).expect("drawn"), "a horse");

    history.rewind(2).expect("one step back");
    assert_eq!(fs::read_to_string(&work).expect("drawn"), "a bigger cat");
    history.rewind(1).expect("back to the start");
    assert!(!work.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_works_in_its_own_app_which_ends_with_it() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let kept = tempfile::tempdir().expect("a folder for the history");
    let stage = stage(folder.path());
    draw(&stage, "a cat").await;

    let lives = UnixListener::bind(folder.path().join(LIFE)).expect("a socket");
    let machine = stage.for_subagent();
    let history = History::open(kept.path());
    stage.keep_files_in(history.clone());
    history.set_checkpoint(1);
    let agents = Stage::of(&*machine).expect("a stage of its own");
    draw(agents, "a dog").await;
    assert_ne!(
        agents.apps().opened()[0].embed,
        stage.apps().opened()[0].embed
    );

    let (mut life, _) = lives.accept().expect("the agent's app runs");
    life.set_read_timeout(Some(PATIENCE)).expect("a timeout");
    drop(machine);
    assert_eq!(life.read(&mut [0]).expect("the agent's app ends"), 0);
    assert_eq!(stage.apps().opened().len(), 1, "the other app stays");

    history.rewind(1).expect("one step back");
    let work = folder.path().join(WORK);
    assert_eq!(fs::read_to_string(&work).expect("drawn"), "a cat");
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_never_removes_a_file_that_could_not_be_kept() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let kept = tempfile::tempdir().expect("a folder for the history");
    let stage = stage(folder.path());
    let history = History::open(kept.path());
    stage.keep_files_in(history.clone());
    let work = folder.path().join(WORK);
    draw(&stage, "a cat").await;
    fs::set_permissions(&work, fs::Permissions::from_mode(0o000)).expect("closed to everyone");

    history.set_checkpoint(1);
    draw(&stage, "a dog").await;
    history.rewind(1).expect("one step back");
    assert!(work.exists());
}
