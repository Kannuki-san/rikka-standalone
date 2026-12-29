use std::io;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use rikka_android_audio::{Format, Player, Recorder, Sound, services};
use rikka_android_fmq::Queue;
use rikka_android_interfaces::android::hardware::audio::core::i_module::{
    OpenInputStreamArguments, OpenOutputStreamArguments,
};
use rikka_android_interfaces::android::hardware::audio::core::stream_descriptor::AudioBuffer;
use rikka_android_interfaces::android::hardware::audio::core::{
    AudioPatch, IModuleProxy, IStreamCommonProxy, IStreamOutProxy, StreamDescriptor,
};
use rikka_android_interfaces::android::media::audio::common::{
    AudioChannelLayout, AudioPortConfig, Int,
};

const LATENCY: Duration = Duration::from_millis(10);
const BURST: i32 = 3;

struct Tape(Sender<Vec<f32>>);

impl Sound for Tape {
    fn player(&self, _: Format) -> io::Result<Box<dyn Player>> {
        Ok(Box::new(Head(self.0.clone())))
    }

    fn recorder(&self, _: Format) -> io::Result<Box<dyn Recorder>> {
        Ok(Box::new(Head(self.0.clone())))
    }
}

struct Head(Sender<Vec<f32>>);

impl Player for Head {
    fn play(&mut self, samples: &[f32]) -> io::Result<()> {
        self.0.send(samples.to_vec()).map_err(io::Error::other)
    }

    fn latency(&self) -> Duration {
        LATENCY
    }
}

impl Recorder for Head {
    fn record(&mut self, samples: &mut [f32]) -> io::Result<()> {
        for (index, sample) in samples.iter_mut().enumerate() {
            *sample = index as f32;
        }
        Ok(())
    }

    fn latency(&self) -> Duration {
        LATENCY
    }
}

struct Nowhere;

impl Sound for Nowhere {
    fn player(&self, _: Format) -> io::Result<Box<dyn Player>> {
        Err(io::ErrorKind::NotFound.into())
    }

    fn recorder(&self, _: Format) -> io::Result<Box<dyn Recorder>> {
        Err(io::ErrorKind::NotFound.into())
    }
}

fn module() -> (IModuleProxy, Receiver<Vec<f32>>) {
    let (sender, played) = channel();
    let [(_, module), ..] = services(Tape(sender));
    (IModuleProxy(module), played)
}

struct Client {
    commands: Queue,
    replies: Queue,
    data: Queue,
}

impl Client {
    fn new(descriptor: StreamDescriptor) -> Self {
        let Some(AudioBuffer::Fmq(Some(data))) = descriptor.audio else {
            panic!("stream has no queue for samples");
        };
        let open = |queue| Queue::open(queue).unwrap();
        Self {
            commands: open(descriptor.command.unwrap()),
            replies: open(descriptor.reply.unwrap()),
            data: open(data),
        }
    }

    fn tell(&mut self, command: i32, value: i32) -> (i32, i32, i64, i32) {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&command.to_le_bytes());
        bytes[4..].copy_from_slice(&value.to_le_bytes());
        let patience = Some(Duration::from_secs(10));
        assert!(self.commands.wait_write(&bytes, patience));
        let mut reply = [0; 56];
        assert!(self.replies.wait_read(&mut reply, patience));
        let number = |at: usize| i32::from_le_bytes(*reply[at..].first_chunk().unwrap());
        let frames = i64::from_le_bytes(*reply[8..].first_chunk().unwrap());
        (number(0), number(4), frames, number(48))
    }
}

fn config(module: &IModuleProxy, name: &str) -> AudioPortConfig {
    let ports = module.get_audio_ports().unwrap();
    let port = ports
        .iter()
        .find(|port| port.name.as_deref() == Some(name))
        .unwrap();
    let unknown = AudioPortConfig {
        port_id: port.id,
        ..AudioPortConfig::default()
    };
    let (is_applied, suggested) = module.set_audio_port_config(&Some(unknown)).unwrap();
    assert!(!is_applied, "half a configuration is only completed");
    let (is_applied, made) = module.set_audio_port_config(&suggested).unwrap();
    assert!(is_applied);
    made.unwrap()
}

#[test]
fn played_samples_reach_the_loudspeaker() {
    let (module, played) = module();
    let config = config(&module, "primary output");
    let speaker = module.get_audio_port_configs().unwrap()[0].id;
    let patch = AudioPatch {
        source_port_config_ids: vec![config.id],
        sink_port_config_ids: vec![speaker],
        ..AudioPatch::default()
    };
    let patch = module.set_audio_patch(&Some(patch)).unwrap().unwrap();
    let wanted = OpenOutputStreamArguments {
        port_config_id: config.id,
        buffer_size_frames: patch.minimum_stream_buffer_size_frames.into(),
        ..OpenOutputStreamArguments::default()
    };
    let opened = module.open_output_stream(&Some(wanted)).unwrap().unwrap();
    let mut client = Client::new(opened.desc.unwrap());

    assert_eq!(
        client.tell(BURST, 0).0,
        -22,
        "a stream has to be started first"
    );
    assert_eq!(client.tell(2, 0), (0, 0, 0, 2));
    let samples: Vec<f32> = (0..1920).map(|sample| sample as f32).collect();
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    assert!(client.data.write(&bytes));
    let heard = 960 - 480;
    assert_eq!(
        client.tell(BURST, bytes.len() as i32),
        (0, bytes.len() as i32, heard, 3)
    );
    assert_eq!(played.recv().unwrap(), samples);
    assert_eq!(client.tell(6, 0).3, 4);
    assert_eq!(client.tell(7, 0).3, 2);
    assert_eq!(client.tell(5, 0).3, 1);

    let common = IStreamOutProxy(opened.stream.unwrap())
        .get_stream_common()
        .unwrap();
    IStreamCommonProxy(common.unwrap()).close().unwrap();
    assert!(played.try_recv().is_err());
}

#[test]
fn the_microphone_fills_what_is_asked_for() {
    let (module, _played) = module();
    let config = config(&module, "primary input");
    let wanted = OpenInputStreamArguments {
        port_config_id: config.id,
        buffer_size_frames: 480,
        ..OpenInputStreamArguments::default()
    };
    let opened = module.open_input_stream(&Some(wanted)).unwrap().unwrap();
    let mut client = Client::new(opened.desc.unwrap());
    client.tell(2, 0);
    assert_eq!(client.tell(BURST, 3840), (0, 3840, 480, 3));
    let mut bytes = vec![0; 3840];
    assert!(client.data.read(&mut bytes));
    assert_eq!(bytes[3836..], 959_f32.to_le_bytes());
}

#[test]
fn without_a_microphone_silence_passes_at_its_pace() {
    const BURSTS: u32 = 5;
    let [(_, module), ..] = services(Nowhere);
    let module = IModuleProxy(module);
    let config = config(&module, "primary input");
    let wanted = OpenInputStreamArguments {
        port_config_id: config.id,
        buffer_size_frames: 480,
        ..OpenInputStreamArguments::default()
    };
    let opened = module.open_input_stream(&Some(wanted)).unwrap().unwrap();
    let mut client = Client::new(opened.desc.unwrap());
    client.tell(2, 0);
    let began = Instant::now();
    for burst in 1..=BURSTS {
        let frames = i64::from(burst) * 480;
        assert_eq!(client.tell(BURST, 3840), (0, 3840, frames, 3));
        let mut bytes = vec![1; 3840];
        assert!(client.data.read(&mut bytes));
        assert!(bytes.iter().all(|byte| *byte == 0));
    }
    assert!(began.elapsed() >= Duration::from_millis(10) * BURSTS);
}

#[test]
fn impossible_wishes_are_refused() {
    let (module, _played) = module();
    let mut wanted = config(&module, "primary output");
    (wanted.id, wanted.sample_rate) = (0, Some(Int { value: 12_345 }));
    let (is_applied, suggested) = module.set_audio_port_config(&Some(wanted)).unwrap();
    assert!(!is_applied);
    let suggested = suggested.unwrap();
    assert_eq!(suggested.sample_rate.unwrap().value, 48_000);
    assert!(matches!(
        suggested.channel_mask,
        Some(AudioChannelLayout::LayoutMask(3))
    ));
    let nothing = OpenOutputStreamArguments {
        port_config_id: 77,
        buffer_size_frames: 480,
        ..OpenOutputStreamArguments::default()
    };
    assert!(module.open_output_stream(&Some(nothing)).is_err());
    assert!(module.get_master_volume().is_err());
}
