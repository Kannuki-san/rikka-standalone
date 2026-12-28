use rikka_android_binder::{Error, Parcelable, Reader, Result, Writer};

use crate::codec::parcelables;
use crate::codecs::{Always, Bool, Extras, Int, List, Long, Maybe, Named, Object, Text};
use crate::{ClipData, ComponentName, Intent, JavaClass, Network, NetworkRequest, Uri};

impl JavaClass for ComponentName {
    const NAME: &'static str = "android.content.ComponentName";
}

parcelables! {
    /// Work an app wants done later, and when it may be.
    JobInfo {
        number: Int,
        extras: Extras,
        transient_extras: Extras,
        clip: Maybe<GrantedClip>,
        service: Named<ComponentName>,
        constraints: Int,
        content: List<Maybe<ContentTrigger>>,
        content_delay: Long,
        longest_content_delay: Long,
        network: Maybe<NetworkRequest>,
        download: Long,
        upload: Long,
        least_chunk: Long,
        least_delay: Long,
        longest_delay: Long,
        is_periodic: Bool,
        is_persisted: Bool,
        interval: Long,
        flexibility: Long,
        first_backoff: Long,
        backoff_kind: Int,
        has_least_delay: Bool,
        has_longest_delay: Bool,
        bias: Int,
        priority: Int,
        flags: Int,
        debug_tags: List<Text>,
        trace_tag: Text,
    }

    GrantedClip {
        clip: Always<ClipData>,
        flags: Int,
    }

    ContentTrigger {
        uri: Always<Uri>,
        flags: Int,
    }

    /// What a service is told of the work it has to do.
    JobParameters {
        number: Int,
        namespace: Text,
        extras: Extras,
        transient_extras: Extras,
        clip: Maybe<GrantedClip>,
        callback: Object,
        is_late: Bool,
        is_expedited: Bool,
        is_wished_by_person: Bool,
        changed: List<Maybe<Uri>>,
        changed_authorities: List<Text>,
        network: Maybe<Network>,
        stop_reason: Int,
        internal_stop_reason: Int,
        debug_stop_reason: Text,
    }

    /// One piece of work out of a queue.
    JobWorkItem {
        intent: Maybe<Intent>,
        extras: Extras,
        download: Long,
        upload: Long,
        least_chunk: Long,
        delivery_count: Int,
        number: Int,
    }
}

/// Which alarm clock is set, and what shows it.
#[derive(Clone, Debug, Default)]
pub struct AlarmClock {
    pub time: i64,
}

impl Parcelable for AlarmClock {
    fn write(&self, parcel: &mut Writer) {
        parcel.i64(self.time);
        parcel.optional_string(None);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let time = parcel.i64()?;
        if parcel.optional_string()?.is_some() {
            parcel.binder()?;
        }
        Ok(Self { time })
    }
}

/// Who pays for work, which nobody asks for here.
#[derive(Clone, Debug, Default)]
pub struct WorkSource;

impl Parcelable for WorkSource {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(0);
        (0..3).for_each(|_| parcel.i32(-1));
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let _count = parcel.i32()?;
        parcel.list(Reader::i32)?;
        parcel.list(Reader::optional_string)?;
        match parcel.i32()? {
            ..=0 => Ok(Self),
            _ => Err(Error::Parcel),
        }
    }
}
