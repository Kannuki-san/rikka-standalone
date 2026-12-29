use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Reader, Result, Writer};
use rikka_android_interfaces::android::media::audio::common::{
    AudioDeviceDescription, AudioDeviceType, AudioStreamType,
};
use rikka_android_interfaces::android::media::{
    IAudioFlingerServiceProxy, IAudioFocusDispatcherProxy, IAudioPolicyServiceProxy, IAudioService,
};
use rikka_android_types::AudioAttributes;
use rikka_sync::Mutex;

use crate::System;
use crate::quiet_services::quiet;

pub(crate) const FLINGER: &str = "media.audio_flinger";
pub(crate) const POLICY: &str = "media.audio_policy";

const LOUDEST: i32 = 15;
const VOICE: i32 = 0;
const LAST_PUBLIC_STREAM: i32 = 11;
const RINGS: i32 = 2;

const GRANTED: i32 = 1;
const GAIN: i32 = 1;
const GAIN_AND_OTHERS_QUIETER: i32 = 3;
const LOSS: i32 = -1;
const LOSS_FOR_A_MOMENT: i32 = -2;
const LOSS_BUT_MAY_BE_QUIETER: i32 = -3;

#[derive(Debug, Default)]
pub(crate) struct Focus(Mutex<Vec<Holder>>);

#[derive(Clone, Debug)]
struct Holder {
    process: i32,
    name: String,
    dispatcher: Option<IAudioFocusDispatcherProxy>,
    kind: i32,
    state: i32,
}

impl Holder {
    fn tell(&mut self, state: i32) {
        if self.state == state {
            return;
        }
        self.state = state;
        if let Some(dispatcher) = &self.dispatcher {
            let name = Some(self.name.clone());
            if let Err(error) = dispatcher.dispatch_audio_focus_change(&state, &name) {
                tracing::debug!(%error, "app does not hear who plays");
            }
        }
    }
}

impl Focus {
    fn take(&self, new: Holder) {
        let mut holders = self.0.lock();
        holders.retain(|holder| holder.name != new.name);
        let loss = match new.kind {
            GAIN => LOSS,
            GAIN_AND_OTHERS_QUIETER => LOSS_BUT_MAY_BE_QUIETER,
            _ => LOSS_FOR_A_MOMENT,
        };
        holders
            .iter_mut()
            .filter(|holder| holder.state > loss)
            .for_each(|holder| holder.tell(loss));
        holders.retain(|holder| holder.state != LOSS);
        holders.push(new);
    }

    fn give_back(&self, is_meant: impl Fn(&Holder) -> bool) {
        let mut holders = self.0.lock();
        let was_last = holders.last().is_some_and(&is_meant);
        holders.retain(|holder| !is_meant(holder));
        if let Some(last) = holders.last_mut().filter(|_| was_last) {
            last.tell(last.kind);
        }
    }

    pub(crate) fn forget_process(&self, process: i32) {
        self.give_back(|holder| holder.process == process);
    }
}

fn is_stream(stream: i32) -> bool {
    (VOICE..=LAST_PUBLIC_STREAM).contains(&stream)
}

#[derive(Debug)]
pub(crate) struct Volumes(Mutex<[(i32, bool); LAST_PUBLIC_STREAM as usize + 1]>);

impl Default for Volumes {
    fn default() -> Self {
        Self(Mutex::new(
            [(LOUDEST, false); LAST_PUBLIC_STREAM as usize + 1],
        ))
    }
}

impl Volumes {
    fn get(&self, stream: i32) -> (i32, bool) {
        let volumes = self.0.lock();
        usize::try_from(stream)
            .ok()
            .and_then(|at| volumes.get(at))
            .copied()
            .unwrap_or((0, false))
    }
}

impl System {
    pub(crate) fn sound_server_began(&self, name: &str, service: &Binder) {
        let told = match name {
            FLINGER => IAudioFlingerServiceProxy(service.clone()).system_ready(),
            POLICY => {
                let policy = IAudioPolicyServiceProxy(service.clone());
                for stream in VOICE..=LAST_PUBLIC_STREAM {
                    let begun = policy
                        .init_stream_volume(&AudioStreamType(stream), &0, &LOUDEST)
                        .and_then(|()| self.apply_volume(&policy, stream));
                    if let Err(error) = begun {
                        tracing::debug!(%error, stream, "sound server has no such stream");
                    }
                }
                self.share_sound_permissions(service)
            }
            _ => Ok(()),
        };
        if let Err(error) = told {
            tracing::warn!(%error, name, "failed to set the sound server up");
        }
    }

    fn apply_volume(&self, policy: &IAudioPolicyServiceProxy, stream: i32) -> Result<()> {
        let (volume, is_muted) = self.volumes.get(stream);
        let devices = [AudioDeviceType::OUT_DEFAULT, AudioDeviceType::OUT_SPEAKER];
        devices.into_iter().try_for_each(|kind| {
            let device = AudioDeviceDescription {
                r#type: kind,
                connection: Some(String::new()),
            };
            policy.set_stream_volume_index(
                &AudioStreamType(stream),
                &Some(device),
                &volume,
                &is_muted,
            )
        })
    }
}

fn write_speaker(answer: &mut Writer) {
    const OUTPUT: i32 = 2;
    const SPEAKER: i32 = 2;
    const NATIVE_SPEAKER: i32 = 2;
    answer.list([()], |answer, ()| {
        answer.i32(1);
        answer.i32(OUTPUT);
        answer.i32(SPEAKER);
        answer.string("");
        answer.string("");
        answer.i32(NATIVE_SPEAKER);
        answer.i32(0);
        answer.i32(0);
    });
}

pub(crate) struct AudioService(pub(crate) Arc<System>);

impl AudioService {
    fn change(&self, stream: i32, change: impl FnOnce(&mut (i32, bool))) -> Result<()> {
        if let Some(volume) = self.0.volumes.0.lock().get_mut(stream as usize) {
            change(volume);
            volume.0 = volume.0.clamp(0, LOUDEST);
        }
        if let Some(policy) = self.0.services.running(POLICY) {
            self.0
                .apply_volume(&IAudioPolicyServiceProxy(policy), stream)?;
        }
        Ok(())
    }

    fn adjust(&self, stream: i32, direction: i32) -> Result<()> {
        const MUTE: i32 = -100;
        const UNMUTE: i32 = 100;
        const TOGGLE: i32 = 101;
        self.change(stream, |(volume, is_muted)| match direction {
            MUTE => *is_muted = true,
            UNMUTE => *is_muted = false,
            TOGGLE => *is_muted = !*is_muted,
            _ => *volume += direction.signum(),
        })
    }
}

impl IAudioService for AudioService {
    fn get_native_interface(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(quiet("android.media.IAudioManagerNative")))
    }

    fn track_player(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        answer.i32(self.0.next_identity());
        Ok(())
    }

    fn track_recorder(&self, _: Caller, _: Option<Binder>) -> Result<i32> {
        Ok(self.0.next_identity())
    }

    fn adjust_stream_volume(
        &self,
        _: Caller,
        stream: i32,
        direction: i32,
        _: i32,
        _: Option<String>,
    ) -> Result<()> {
        self.adjust(stream, direction)
    }

    fn adjust_stream_volume_with_attribution(
        &self,
        _: Caller,
        stream: i32,
        direction: i32,
        _: i32,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<()> {
        self.adjust(stream, direction)
    }

    fn set_stream_volume(
        &self,
        _: Caller,
        stream: i32,
        volume: i32,
        _: i32,
        _: Option<String>,
    ) -> Result<()> {
        self.change(stream, |own| own.0 = volume)
    }

    fn set_stream_volume_with_attribution(
        &self,
        _: Caller,
        stream: i32,
        volume: i32,
        _: i32,
        _: Option<String>,
        _: Option<String>,
    ) -> Result<()> {
        self.change(stream, |own| own.0 = volume)
    }

    fn is_stream_mute(&self, _: Caller, stream: i32) -> Result<bool> {
        Ok(self.0.volumes.get(stream).1)
    }

    fn get_stream_volume(&self, _: Caller, stream: i32) -> Result<i32> {
        let (volume, is_muted) = self.0.volumes.get(stream);
        Ok(if is_muted { 0 } else { volume })
    }

    fn get_stream_min_volume(&self, _: Caller, _: i32) -> Result<i32> {
        Ok(0)
    }

    fn get_stream_max_volume(&self, _: Caller, _: i32) -> Result<i32> {
        Ok(LOUDEST)
    }

    fn get_last_audible_stream_volume(&self, _: Caller, stream: i32) -> Result<i32> {
        Ok(self.0.volumes.get(stream).0)
    }

    fn get_ringer_mode_external(&self, _: Caller) -> Result<i32> {
        Ok(RINGS)
    }

    fn get_ringer_mode_internal(&self, _: Caller) -> Result<i32> {
        Ok(RINGS)
    }

    fn is_valid_ringer_mode(&self, _: Caller, mode: i32) -> Result<bool> {
        Ok((0..=RINGS).contains(&mode))
    }

    fn get_stream_type_alias(&self, _: Caller, stream: i32) -> Result<i32> {
        Ok(if is_stream(stream) { stream } else { VOICE })
    }

    fn get_ui_sounds_stream_type(&self, _: Caller) -> Result<i32> {
        const SYSTEM: i32 = 1;
        Ok(SYSTEM)
    }

    fn is_music_active(&self, _: Caller, _: bool) -> Result<bool> {
        Ok(self.0.focus.0.lock().iter().any(|holder| holder.state > 0))
    }

    fn get_device_mask_for_stream(&self, _: Caller, _: i32) -> Result<i32> {
        const SPEAKER: i32 = 1 << 1;
        Ok(SPEAKER)
    }

    fn get_devices_for_attributes(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        write_speaker(answer);
        Ok(())
    }

    fn get_devices_for_attributes_and_uid(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        write_speaker(answer);
        Ok(())
    }

    fn get_devices_for_attributes_unprotected(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        write_speaker(answer);
        Ok(())
    }

    fn request_audio_focus(
        &self,
        caller: Caller,
        _: Option<AudioAttributes>,
        kind: i32,
        _: Option<Binder>,
        dispatcher: Option<Binder>,
        name: Option<String>,
        _: Option<String>,
        _: Option<String>,
        _: i32,
        _: Option<Binder>,
        _: i32,
        _: Option<Binder>,
    ) -> Result<i32> {
        self.0.focus.take(Holder {
            process: caller.process,
            name: name.unwrap_or_default(),
            dispatcher: dispatcher.map(IAudioFocusDispatcherProxy),
            kind,
            state: kind,
        });
        Ok(GRANTED)
    }

    fn abandon_audio_focus(
        &self,
        _: Caller,
        _: Option<Binder>,
        name: Option<String>,
        _: Option<AudioAttributes>,
        _: Option<String>,
        _: Option<Binder>,
    ) -> Result<i32> {
        self.0
            .focus
            .give_back(|holder| Some(&holder.name) == name.as_ref());
        Ok(GRANTED)
    }

    fn unregister_audio_focus_client(&self, _: Caller, name: Option<String>) -> Result<()> {
        self.0
            .focus
            .give_back(|holder| Some(&holder.name) == name.as_ref());
        Ok(())
    }
}
