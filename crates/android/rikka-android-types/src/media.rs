use crate::codec::parcelables;
use crate::codecs::{Extras, Float, Int, List, Long, Maybe, Styled, Text};
use crate::{AudioAttributes, JavaClass};

parcelables! {
    /// What is played: names and values that programs agree on.
    MediaMetadata {
        values: Extras,
        largest_picture: Int,
    }

    /// Whether and where something plays, and what can be done about it.
    PlaybackState {
        state: Int,
        position: Long,
        speed: Float,
        update_time: Long,
        buffered: Long,
        actions: Long,
        custom_actions: List<Maybe<PlaybackAction>>,
        active_item: Long,
        error: Styled,
        extras: Extras,
    }

    PlaybackAction {
        action: Text,
        name: Styled,
        icon: Int,
        extras: Extras,
    }

    /// What the person thinks of what is played.
    Rating {
        style: Int,
        value: Float,
    }

    /// How loud something plays, and where.
    PlaybackInfo {
        kind: Int,
        volume_control: Int,
        most_volume: Int,
        volume: Int,
        attributes: crate::codecs::Named<AudioAttributes>,
        volume_control_name: Text,
    }
}

impl JavaClass for AudioAttributes {
    const NAME: &'static str = "android.media.AudioAttributes";
}
