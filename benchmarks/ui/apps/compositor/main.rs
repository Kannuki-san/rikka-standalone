use std::process::ExitCode;

use rikka_compositor::{Extent, Launch};

fn main() -> ExitCode {
    rikka_heap::return_large_glibc_blocks();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [width, height, socket] = arguments.as_slice() else {
        eprintln!("usage: ui-compositor <width> <height> <socket>");
        return ExitCode::FAILURE;
    };
    let (Ok(width), Ok(height)) = (width.parse(), height.parse()) else {
        eprintln!("the size is not two numbers: {width} {height}");
        return ExitCode::FAILURE;
    };
    let launch = Launch::headless(Extent { width, height })
        .private_bus()
        .desktop(false)
        .socket(socket);
    rikka_compositor::install_logging(launch.journal());
    unsafe { rikka_gpu_drivers::narrow_system() };
    match launch.start().and_then(|mut compositor| compositor.run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
