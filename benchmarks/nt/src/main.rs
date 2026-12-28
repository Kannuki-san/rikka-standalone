mod d3d11;
mod d3d12;
mod d3d9;
mod deferred;
mod pace;
mod shader;
mod window;

use std::process::ExitCode;
use std::time::Duration;

use pace::Pace;
use window::Window;
use windows::core::Result;

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const PASS_SIDE: u32 = 512;
const PASSES: u32 = 200;
const DRAWS: u32 = 10_000;
const LAYERS: u32 = 64;
const PICTURES: u32 = 64;
const LAYERS_OF_MATERIAL: u32 = 12;
const PICTURE_SIDE: u32 = 64;
const ROW_COUNT: usize = 64;

const USAGE: &str = "usage: nt-frames <d3d9|d3d11|d3d12> <draws|tables|materials|lists|rows|passes|targets|dispatches|readback> [seconds]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene {
    Draws,
    Tables,
    Materials,
    Lists,
    Rows,
    Passes,
    Targets,
    Dispatches,
    Readback,
}

impl Scene {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "draws" => Self::Draws,
            "tables" => Self::Tables,
            "materials" => Self::Materials,
            "lists" => Self::Lists,
            "rows" => Self::Rows,
            "passes" => Self::Passes,
            "targets" => Self::Targets,
            "dispatches" => Self::Dispatches,
            "readback" => Self::Readback,
            _ => return None,
        })
    }
}

trait Renderer {
    fn draw(&mut self, frame: u32) -> Result<()>;

    fn present(&mut self) -> Result<()>;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Drawn {
    place: [f32; 4],
    tint: [f32; 4],
    beyond: [[f32; 4]; 14],
}

impl Drawn {
    fn new(index: u32, frame: u32) -> Self {
        const ACROSS: u32 = 125;
        const DOWN: u32 = DRAWS / ACROSS;
        let [across, down] = [2.0 / ACROSS as f32, 2.0 / DOWN as f32];
        let shift = (frame % 100) as f32 / 100.0;
        Self {
            place: [
                (index % ACROSS) as f32 * across - 1.0,
                (index / ACROSS) as f32 * down - 1.0,
                across * 0.8,
                down * 0.8,
            ],
            tint: [shift, 1.0 - shift, 0.5, 1.0],
            beyond: [[0.0; 4]; 14],
        }
    }
}

fn rows() -> [[f32; 4]; ROW_COUNT] {
    std::array::from_fn(|row| [row as f32 / 2048.0; 4])
}

fn picture(index: u32) -> Vec<u32> {
    (0..PICTURE_SIDE * PICTURE_SIDE)
        .map(|at| 0xff00_0000 | (at * 0x0001_0305) ^ (index * 0x0004_0201))
        .collect()
}

fn run(api: &str, scene: Scene, lasting: Duration) -> Result<Option<Pace>> {
    let window = Window::open(WIDTH, HEIGHT)?;
    let mut renderer: Box<dyn Renderer> = match api {
        "d3d9" => Box::new(d3d9::Direct3D9::new(&window, scene)?),
        "d3d11" => Box::new(d3d11::Direct3D11::new(&window, scene)?),
        "d3d12" => Box::new(d3d12::Direct3D12::new(&window, scene)?),
        _ => return Ok(None),
    };
    let mut pace = Pace::new(lasting);
    let mut frame = 0;
    while !pace.is_over() && window.serve() {
        renderer.draw(frame)?;
        pace.recorded();
        renderer.present()?;
        pace.presented();
        frame += 1;
    }
    Ok(Some(pace))
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let api = arguments.next().unwrap_or_default();
    let scene = arguments.next().and_then(|name| Scene::named(&name));
    let seconds = arguments.next().map_or(Ok(5), |text| text.parse());
    let (Some(scene), Ok(seconds)) = (scene, seconds) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match run(&api, scene, Duration::from_secs(seconds)) {
        Ok(Some(pace)) => {
            println!("{api} {scene:?}: {pace}");
            ExitCode::SUCCESS
        }
        Ok(None) => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
