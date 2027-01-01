use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ade_browser::Engine;
use ade_stage::{AgentApp, AgentProgram, Embedding, HostedApps, Installed, OpenedApp, Stage};
use ade_tools::{CLOSE_APP, Machine as _, Toolbox, facts};
use rikka_assist::{Documents, Effect, Kit, KitTool, Params, Prepared, ToolRegistration};
use rikka_embed::Embed;
use rikka_file_edit::History;
use rikka_picture::SharedGpu;
use rikka_tool::{Function, Reply, Schema, Tool, Value};
use serde_json::json;

const PATIENCE: Duration = Duration::from_secs(20);
const LASTING: Duration = Duration::from_secs(600);
const UNSAVED: &str = "an unsaved ";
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
    let unsaved = Arc::new(AtomicBool::new(false));
    let saving = Arc::clone(&unsaved);
    let drawing = Function::new(declared[0].clone(), move |input: Value| {
        let on = screen.exists();
        let shape = input["shape"].as_str().unwrap_or_default();
        saving.store(shape.starts_with(UNSAVED), Ordering::Relaxed);
        put_in_place(shape);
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
    .expect("the tools are offered")
    .with_documents(move |answer| {
        answer.send(Documents {
            files: vec![PathBuf::from(WORK)],
            unsaved: unsaved.load(Ordering::Relaxed),
        })
    });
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
    closing_after(LASTING, folder)
}

fn closing_after(patience: Duration, folder: &Path) -> Stage {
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
    Stage::new(engine, installed(folder), embedding, patience, folder)
}

async fn close(stage: &Stage, folder: &Path, input: Value) -> Reply {
    let toolbox = Toolbox::builder(folder)
        .machine(stage.clone())
        .build()
        .expect("the tools are declared");
    let facts = facts().expect("the shipped documents parse");
    let name = facts
        .get(&format!("{CLOSE_APP}_tool"))
        .expect("the tool has a name");
    let tool = toolbox
        .functions()
        .iter()
        .find(|function| function.name() == name)
        .expect("the tool is declared");
    tool.call(input).await.expect("the tool answers")
}

fn emptied(changes: &Receiver<Vec<OpenedApp>>, patience: Duration) -> bool {
    std::iter::from_fn(|| changes.recv_timeout(patience).ok()).any(|opened| opened.is_empty())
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
    assert!(emptied(&changes, PATIENCE), "the closed app leaves");

    draw(&stage, "a bird").await;
    let again = stage.apps().opened();
    assert_ne!(again[0].id, opened[0].id);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_nobody_uses_closes_once_everything_is_saved() {
    let unused = Duration::from_secs(1);
    let folder = tempfile::tempdir().expect("a folder for the app");
    let stage = closing_after(unused, folder.path());
    let changes = watched(stage.apps());

    draw(&stage, &format!("{UNSAVED}cat")).await;
    assert!(!emptied(&changes, unused * 3), "unsaved changes keep it");

    draw(&stage, "a cat").await;
    let kept = stage.keep_open();
    assert!(!emptied(&changes, unused * 3), "what is kept stays");
    drop(kept);
    assert!(emptied(&changes, PATIENCE), "the unused app closes");

    let told = draw(&stage, "a dog").await;
    assert!(told.contains("Sketch had closed"), "{told}");
    assert!(told.contains(WORK), "{told}");
    let told = draw(&stage, "a dog").await;
    assert!(!told.contains("had closed"), "told once: {told}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_closes_an_app_but_loses_nothing_unsaved_by_accident() {
    let folder = tempfile::tempdir().expect("a folder for the app");
    let stage = stage(folder.path());
    let apps = json!(["sketch", "Browser"]);

    draw(&stage, &format!("{UNSAVED}cat")).await;
    let refused = close(&stage, folder.path(), json!({ "apps": apps })).await;
    assert!(refused.is_failed());
    assert!(
        refused.text().contains("unsaved changes"),
        "{}",
        refused.text()
    );
    assert!(stage.is_open());

    let discarding = json!({ "apps": apps, "discard": true });
    let closed = close(&stage, folder.path(), discarding).await;
    assert_eq!(closed.text(), "sketch closed\nBrowser was not open");
    assert!(!stage.is_open());

    draw(&stage, "a cat").await;
    let closed = close(&stage, folder.path(), json!({ "apps": apps })).await;
    assert!(!closed.is_failed(), "{}", closed.text());
    assert!(!stage.is_open());

    let unknown = close(&stage, folder.path(), json!({ "apps": ["Sketches"] })).await;
    assert!(unknown.is_failed());
    assert!(unknown.text().contains(KIT.name()), "{}", unknown.text());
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
        Stage::confined(installed, embedding, LASTING, folder.path())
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
