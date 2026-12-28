use std::collections::BTreeMap;
use std::sync::Arc;

use crate::{Keeper, Start};

/// A program of Android that serves apps beside us.
#[derive(Debug)]
struct Daemon {
    program: &'static str,
    user: u32,
    groups: &'static [u32],
    services: &'static [&'static str],
}

const AUDIO: u32 = 1005;
const CAMERA: u32 = 1006;
const MEDIA: u32 = 1013;
const MEDIA_DRM: u32 = 1031;
const MEDIA_EXTRACTOR: u32 = 1040;
const AUDIO_SERVER: u32 = 1041;
const MEDIA_CODEC: u32 = 1046;
const INTERNET: u32 = 3003;

const DAEMONS: [Daemon; 5] = [
    Daemon {
        program: "/system/bin/audioserver",
        user: AUDIO_SERVER,
        groups: &[AUDIO, CAMERA, MEDIA, MEDIA_DRM],
        services: &[
            "media.audio_flinger",
            "media.audio_policy",
            "media.aaudio",
            "media.log",
        ],
    },
    Daemon {
        program: "/system/bin/mediaserver",
        user: MEDIA,
        groups: &[AUDIO, CAMERA, MEDIA_DRM, INTERNET],
        services: &[
            "media.player",
            "media.resource_manager",
            "media.resource_observer",
        ],
    },
    Daemon {
        program: "/system/bin/mediacodeclist_generator",
        user: MEDIA,
        groups: &[MEDIA],
        services: &["media.codeclist.generator"],
    },
    Daemon {
        program: "/system/bin/mediaextractor",
        user: MEDIA_EXTRACTOR,
        groups: &[AUDIO, CAMERA, MEDIA, MEDIA_DRM],
        services: &["media.extractor"],
    },
    Daemon {
        program: "/apex/com.android.media.swcodec/bin/mediaswcodec",
        user: MEDIA_CODEC,
        groups: &[CAMERA, MEDIA_DRM],
        services: &["android.hardware.media.c2.IComponentStore/software"],
    },
];

/// The programs that run, which begin when somebody first looks for what they
/// serve.
#[derive(Debug)]
pub(crate) struct Daemons {
    keeper: Arc<dyn Keeper>,
    running: BTreeMap<&'static str, i32>,
}

impl Daemons {
    pub(crate) fn new(keeper: Arc<dyn Keeper>) -> Self {
        Self {
            keeper,
            running: BTreeMap::new(),
        }
    }

    /// All that programs serve.
    pub(crate) fn names() -> impl Iterator<Item = &'static str> {
        DAEMONS
            .iter()
            .flat_map(|daemon| daemon.services.iter().copied())
    }

    /// Whether a program serves something of this name.
    pub(crate) fn serve(name: &str) -> bool {
        Self::names().any(|known| known == name)
    }

    /// Starts the program that serves a name, unless it runs already.
    pub(crate) fn begin(&mut self, name: &str) {
        let Some(daemon) = DAEMONS
            .iter()
            .find(|daemon| daemon.services.contains(&name))
        else {
            return;
        };
        if self.running.contains_key(daemon.program) {
            return;
        }
        let started = self.keeper.start(Start {
            user: daemon.user,
            groups: daemon.groups.to_vec(),
            program: daemon.program.to_owned(),
            arguments: Vec::new(),
        });
        match started {
            Ok(process) => {
                tracing::info!(program = daemon.program, process, "started for {name}");
                self.running.insert(daemon.program, process);
            }
            Err(error) => {
                tracing::error!(%error, program = daemon.program, "failed to start");
            }
        }
    }

    /// The names a program served that has ended.
    pub(crate) fn ended(&mut self, process: i32) -> &'static [&'static str] {
        let program = self.running.iter().find(|(_, known)| **known == process);
        let Some(program) = program.map(|(program, _)| *program) else {
            return &[];
        };
        tracing::warn!(program, process, "ended");
        self.running.remove(program);
        let daemon = DAEMONS.iter().find(|daemon| daemon.program == program);
        daemon.map_or(&[], |daemon| daemon.services)
    }
}
