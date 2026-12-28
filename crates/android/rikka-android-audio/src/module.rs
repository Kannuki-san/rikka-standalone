use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Error, Exception, Result};
use rikka_android_interfaces::android::hardware::audio::core::i_module::{
    OpenInputStreamArguments, OpenInputStreamReturn, OpenOutputStreamArguments,
    OpenOutputStreamReturn, SupportedPlaybackRateFactors,
};
use rikka_android_interfaces::android::hardware::audio::core::{
    AudioPatch, AudioRoute, IModule, IStreamInServer, IStreamOutServer, StreamDescriptor,
};
use rikka_android_interfaces::android::media::audio::common::{AudioPort, AudioPortConfig};
use rikka_sync::Mutex;

use crate::ports::{
    FIRST_FREE, INPUT, MICROPHONE, OUTPUT, RATE, SPEAKER, fits, layout_of, ports, routes,
    usual_config,
};
use crate::sound::{Format, Sound};
use crate::stream::Stream;

/// How many frames the server hands over at a time.
const PERIOD: i32 = 480;
const PERIODS: i64 = 2;
const LATENCY: i32 = 20;
const LONGEST_BUFFER: i64 = 1 << 16;

/// The one sound card of the device.
pub(crate) struct Module {
    sound: Arc<dyn Sound>,
    ports: Vec<AudioPort>,
    routing: Mutex<Routing>,
}

/// What the sound server has set up.
struct Routing {
    configs: Vec<AudioPortConfig>,
    patches: Vec<AudioPatch>,
    last: i32,
}

impl Routing {
    fn next(&mut self) -> i32 {
        self.last += 1;
        self.last
    }
}

fn wrong(what: &str) -> Error {
    Error::exception(Exception::IllegalArgument, what)
}

fn unsupported() -> Error {
    Error::exception(Exception::UnsupportedOperation, "desktop cannot do this")
}

impl Module {
    pub(crate) fn new(sound: Box<dyn Sound>) -> Self {
        let ports = ports();
        let devices = ports
            .iter()
            .filter(|port| [SPEAKER, MICROPHONE].contains(&port.id));
        let configs = devices.map(|port| AudioPortConfig {
            id: port.id,
            ..usual_config(port)
        });
        Self {
            sound: sound.into(),
            routing: Mutex::new(Routing {
                configs: configs.collect(),
                patches: Vec::new(),
                last: FIRST_FREE,
            }),
            ports,
        }
    }

    fn port(&self, number: i32) -> Result<&AudioPort> {
        let mut ports = self.ports.iter();
        ports
            .find(|port| port.id == number)
            .ok_or_else(|| wrong("there is no such port"))
    }

    fn open(&self, config: i32, frames: i64, port: i32) -> Result<(Stream, StreamDescriptor)> {
        let routing = self.routing.lock();
        let config = routing.configs.iter().find(|known| known.id == config);
        let config = config.filter(|config| config.port_id == port);
        let config = config.ok_or_else(|| wrong("there is no such configuration"))?;
        if !(1..=LONGEST_BUFFER).contains(&frames) {
            return Err(wrong("buffer has an impossible length"));
        }
        let layout = layout_of(config).ok_or_else(|| wrong("stream has no channels"))?;
        let format = Format {
            rate: RATE as u32,
            channels: layout.count_ones() as u16,
        };
        let frames = frames.max(i64::from(PERIOD) * PERIODS) as usize;
        Ok(Stream::begin(
            Arc::clone(&self.sound),
            format,
            frames,
            port == INPUT,
        )?)
    }
}

impl IModule for Module {
    const INTERFACE_VERSION: i32 = 4;

    fn get_audio_ports(&self, _: Caller) -> Result<Vec<AudioPort>> {
        Ok(self.ports.clone())
    }

    fn get_audio_port(&self, _: Caller, number: i32) -> Result<Option<AudioPort>> {
        self.port(number).cloned().map(Some)
    }

    fn get_audio_port_configs(&self, _: Caller) -> Result<Vec<AudioPortConfig>> {
        Ok(self.routing.lock().configs.clone())
    }

    fn get_audio_routes(&self, _: Caller) -> Result<Vec<AudioRoute>> {
        Ok(routes())
    }

    fn get_audio_routes_for_audio_port(&self, _: Caller, port: i32) -> Result<Vec<AudioRoute>> {
        self.port(port)?;
        let touches = |route: &AudioRoute| {
            route.sink_port_id == port || route.source_port_ids.contains(&port)
        };
        Ok(routes().into_iter().filter(touches).collect())
    }

    fn get_audio_patches(&self, _: Caller) -> Result<Vec<AudioPatch>> {
        Ok(self.routing.lock().patches.clone())
    }

    fn set_audio_port_config(
        &self,
        _: Caller,
        wanted: Option<AudioPortConfig>,
    ) -> Result<(bool, Option<AudioPortConfig>)> {
        let wanted = wanted.ok_or(Error::Parcel)?;
        let mut routing = self.routing.lock();
        let known = routing
            .configs
            .iter()
            .position(|config| config.id == wanted.id);
        let number = match (wanted.id, known) {
            (0, _) => wanted.port_id,
            (_, Some(at)) => routing.configs[at].port_id,
            (_, None) => return Err(wrong("there is no such configuration")),
        };
        let port = self.port(number)?;
        let usual = match known {
            Some(at) => routing.configs[at].clone(),
            None => usual_config(port),
        };
        let is_complete = fits(port, &wanted);
        let mut suggested = AudioPortConfig {
            ext: wanted.ext.clone().or(usual.ext.clone()),
            gain: wanted.gain.clone(),
            ..usual.clone()
        };
        if is_complete {
            suggested.channel_mask = wanted.channel_mask.or(usual.channel_mask);
            suggested.sample_rate = wanted.sample_rate.or(usual.sample_rate);
            match known {
                Some(at) => routing.configs[at] = suggested.clone(),
                None => {
                    suggested.id = routing.next();
                    routing.configs.push(suggested.clone());
                }
            }
        }
        Ok((is_complete, Some(suggested)))
    }

    fn reset_audio_port_config(&self, _: Caller, number: i32) -> Result<()> {
        let mut routing = self.routing.lock();
        let is_used = routing.patches.iter().any(|patch| {
            patch.source_port_config_ids.contains(&number)
                || patch.sink_port_config_ids.contains(&number)
        });
        if is_used {
            return Err(Error::exception(
                Exception::IllegalState,
                "configuration is in use",
            ));
        }
        if number >= FIRST_FREE {
            routing.configs.retain(|config| config.id != number);
        }
        Ok(())
    }

    fn set_audio_patch(&self, _: Caller, wanted: Option<AudioPatch>) -> Result<Option<AudioPatch>> {
        let mut patch = wanted.ok_or(Error::Parcel)?;
        let mut routing = self.routing.lock();
        let ends = patch
            .source_port_config_ids
            .iter()
            .chain(&patch.sink_port_config_ids);
        let is_known = |number: &i32| routing.configs.iter().any(|config| config.id == *number);
        if patch.sink_port_config_ids.is_empty() || !ends.into_iter().all(is_known) {
            return Err(wrong("there is no such configuration"));
        }
        patch.minimum_stream_buffer_size_frames = PERIOD;
        patch.latencies_ms = vec![LATENCY; patch.sink_port_config_ids.len()];
        match routing
            .patches
            .iter()
            .position(|known| known.id == patch.id)
        {
            Some(at) => routing.patches[at] = patch.clone(),
            None => {
                patch.id = routing.next();
                routing.patches.push(patch.clone());
            }
        }
        Ok(Some(patch))
    }

    fn reset_audio_patch(&self, _: Caller, number: i32) -> Result<()> {
        self.routing
            .lock()
            .patches
            .retain(|patch| patch.id != number);
        Ok(())
    }

    fn open_output_stream(
        &self,
        _: Caller,
        wanted: Option<OpenOutputStreamArguments>,
    ) -> Result<Option<OpenOutputStreamReturn>> {
        let wanted = wanted.ok_or(Error::Parcel)?;
        let (stream, desc) = self.open(wanted.port_config_id, wanted.buffer_size_frames, OUTPUT)?;
        Ok(Some(OpenOutputStreamReturn {
            stream: Some(Binder::new(IStreamOutServer(stream))),
            desc: Some(desc),
        }))
    }

    fn open_input_stream(
        &self,
        _: Caller,
        wanted: Option<OpenInputStreamArguments>,
    ) -> Result<Option<OpenInputStreamReturn>> {
        let wanted = wanted.ok_or(Error::Parcel)?;
        let (stream, desc) = self.open(wanted.port_config_id, wanted.buffer_size_frames, INPUT)?;
        Ok(Some(OpenInputStreamReturn {
            stream: Some(Binder::new(IStreamInServer(stream))),
            desc: Some(desc),
        }))
    }

    fn get_supported_playback_rate_factors(
        &self,
        _: Caller,
    ) -> Result<Option<SupportedPlaybackRateFactors>> {
        Err(unsupported())
    }

    fn get_master_mute(&self, _: Caller) -> Result<bool> {
        Err(unsupported())
    }

    fn set_master_mute(&self, _: Caller, _: bool) -> Result<()> {
        Err(unsupported())
    }

    fn get_master_volume(&self, _: Caller) -> Result<f32> {
        Err(unsupported())
    }

    fn set_master_volume(&self, _: Caller, _: f32) -> Result<()> {
        Err(unsupported())
    }

    fn get_a_audio_mixer_burst_count(&self, _: Caller) -> Result<i32> {
        Err(unsupported())
    }

    fn get_a_audio_hardware_burst_min_usec(&self, _: Caller) -> Result<i32> {
        Err(unsupported())
    }
}
