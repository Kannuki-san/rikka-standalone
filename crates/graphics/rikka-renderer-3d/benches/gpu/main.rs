mod allocations;
mod cast;
mod client;
mod desktop;
mod figures;
mod gpu_times;
mod measure;
mod scenario;
mod studio;

use rikka_renderer::Renderer;
use rikka_test_bench::Arguments;

use allocations::Counting;
use gpu_times::GpuTimes;
use measure::{Pacing, measure};
use scenario::Scenario;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const FRAMES: usize = 900;

const DISPLAY_HZ: u32 = 180;

fn main() {
    let arguments = Arguments::read();
    let rate = arguments.value("hz").unwrap_or(DISPLAY_HZ);
    let frames = arguments.value("frames").unwrap_or(FRAMES);
    let times = match arguments.has("untimed") {
        true => GpuTimes::default(),
        false => GpuTimes::install(),
    };
    let mut renderer = Renderer::new(
        &rikka_gpu::Gpu::builder()
            .app_name("render-bench")
            .ray_tracing()
            .build()
            .expect("Vulkan 1.4 device"),
    )
    .expect("Vulkan 1.4 device");
    for scenario in Scenario::ALL {
        if !arguments.picks(scenario.name()) {
            continue;
        }
        if scenario.traces_rays() && !renderer.gpu().traces_rays() {
            println!("{}: skipped, this GPU cannot trace rays", scenario.name());
            continue;
        }
        let measured = measure(&mut renderer, &times, scenario, frames, Pacing::hz(rate));
        assert_eq!(
            measured.frames(),
            frames,
            "{} drew too few frames",
            scenario.name()
        );
        println!("{measured}");
        if let Some(allocated) = measured.steady_allocations() {
            assert_eq!(
                allocated,
                0,
                "{} allocates in steady frames:\n{}",
                scenario.name(),
                measured.steady_traces().join("\n----\n")
            );
        }
    }
}
