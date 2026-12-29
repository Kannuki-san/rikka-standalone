mod chrome;
mod confinement;
mod following;
mod ground;
mod model;
mod picture;
mod video;

use std::error::Error;
use std::process::ExitCode;

use rikka_assist::Kit;
use rikka_i18n::{Label, tr};

rikka_app::global_allocator!();

#[derive(Clone, Copy, Debug)]
enum Workshop {
    Model,
    Picture,
    Video,
}

impl Workshop {
    fn asked_for() -> Option<Workshop> {
        match std::env::args().next_back()?.as_str() {
            "model" => Some(Workshop::Model),
            "picture" => Some(Workshop::Picture),
            "video" => Some(Workshop::Video),
            _ => None,
        }
    }

    fn kit(self) -> &'static Kit {
        match self {
            Workshop::Model => &ade_model_tools::KIT,
            Workshop::Picture => &ade_picture_tools::KIT,
            Workshop::Video => &ade_video_tools::KIT,
        }
    }

    fn title(self) -> Label {
        match self {
            Workshop::Model => tr!("modeler.title"),
            Workshop::Picture => tr!("picture.title"),
            Workshop::Video => tr!("video.title"),
        }
    }

    /// Tells of the tools without opening a window.
    fn describe(self) -> Result<(), Box<dyn Error>> {
        rikka_i18n::embedded!().build()?.install();
        Ok(self.kit().serve_launch(self.title())?)
    }

    fn run(self) -> Result<(), Box<dyn Error>> {
        let ran = match self {
            Workshop::Model => model::run(),
            Workshop::Picture => picture::run(),
            Workshop::Video => video::run(),
        };
        Ok(ran?)
    }
}

fn main() -> ExitCode {
    rikka_log::keep_beside_program();
    let is_confined = std::env::args().any(|argument| argument == confinement::CONFINED);
    if is_confined && let Err(error) = confinement::enter() {
        eprintln!("the workshop cannot be kept inside its folder: {error}");
        return ExitCode::FAILURE;
    }
    let is_describing = rikka_assist::launched_for_tools();
    let Some(workshop) = Workshop::asked_for() else {
        eprintln!("rikka-ade-studio is started by ADE");
        return ExitCode::FAILURE;
    };
    let ran = match is_describing {
        true => workshop.describe(),
        false if rikka_assist::is_hosted() || cfg!(debug_assertions) => workshop.run(),
        false => {
            eprintln!("rikka-ade-studio is started by ADE");
            return ExitCode::FAILURE;
        }
    };
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, ?workshop, "the workshop failed");
            ExitCode::FAILURE
        }
    }
}
