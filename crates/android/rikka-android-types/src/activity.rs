use rikka_android_binder::{Binder, Error, Parcelable, Reader, Result, Writer};

use crate::codec::parcelables;
use crate::codecs::{Always, Bool, Extras, Float, Int, List, Long, Maybe, Object, Text};
use crate::package::ProviderInfo;
use crate::{ActivityInfo, Codec, Configuration, Intent, MergedConfiguration, Rect};

parcelables! {
    CameraCompatibilityInfo {
        rotate_and_crop: Int,
        overrides_sensor_orientation: Bool,
        is_letterboxed: Bool,
        display_rotation: Int,
        allows_inverse_display: Bool,
    }

    /// How an app made for other screens is fitted to this one.
    CompatibilityInfo {
        flags: Int,
        density: Int,
        scale: Float,
        inverted_scale: Float,
        density_scale: Float,
        inverted_density_scale: Float,
        camera: Maybe<CameraCompatibilityInfo>,
        override_density_displays: List<Int>,
    }

    ActivityWindowInfo {
        is_embedded: Bool,
        task_bounds: Always<Rect>,
        fragment_bounds: Always<Rect>,
    }

    /// What an activity that was started for a result gave back.
    ResultInfo {
        who: Text,
        request: Int,
        result: Int,
        data: Maybe<Intent>,
        caller: Object,
    }

    /// An intent a service was started with.
    ServiceStart {
        is_task_removed: Bool,
        number: Int,
        flags: Int,
        intent: Maybe<Intent>,
    }

    ReferrerIntent {
        intent: Always<Intent>,
        referrer: Text,
        caller: Object,
    }

    ProfilerInfo {
        file: Text,
        has_file: Bool,
        sampling_interval: Int,
        stops_by_itself: Bool,
        streams: Bool,
        agent: Text,
        attaches_during_bind: Bool,
        flags: Int,
        profiles_long_methods: Bool,
        duration: Long,
    }

    /// A provider of another app.
    ContentProviderHolder {
        info: Always<ProviderInfo>,
        provider: Object,
        connection: Object,
        needs_no_release: Bool,
        is_local: Bool,
        needs_no_release_if_unstable: Bool,
    }

    /// Everything an activity begins with.
    ActivityLaunch {
        token: Object,
        identity: Int,
        configuration: Maybe<Configuration>,
        override_configuration: Maybe<Configuration>,
        device: Int,
        referrer: Text,
        voice_interactor: Object,
        process_state: Int,
        state: Extras,
        persistent_state: Extras,
        results: List<Maybe<ResultInfo>>,
        new_intents: List<Maybe<ReferrerIntent>>,
        scene_transition: Maybe<Nothing>,
        is_forward: Bool,
        profiler: Maybe<ProfilerInfo>,
        assist_token: Object,
        controller: Object,
        shareable_token: Object,
        is_from_bubble: Bool,
        fragment_token: Object,
        caller_token: Object,
        window: Maybe<ActivityWindowInfo>,
        display: Int,
        intent: Maybe<Intent>,
        info: Maybe<ActivityInfo>,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Nothing;

impl Parcelable for Nothing {
    fn write(&self, _: &mut Writer) {}

    fn read(_: &mut Reader) -> Result<Self> {
        Err(Error::Parcel)
    }
}

/// One step of the life of an activity.
#[derive(Clone, Debug)]
pub enum TransactionItem {
    Launch(Box<ActivityLaunch>),
    Resume {
        activity: Binder,
        process_state: i32,
        is_forward: bool,
    },
    Pause {
        activity: Binder,
        is_finishing: bool,
    },
    Stop {
        activity: Binder,
    },
    Destroy {
        activity: Binder,
        is_finishing: bool,
    },
    Results {
        activity: Binder,
        results: Vec<Option<ResultInfo>>,
    },
    NewIntents {
        activity: Binder,
        intents: Vec<Option<ReferrerIntent>>,
        resumes: bool,
    },
    TopResumed {
        activity: Binder,
        is_on_top: bool,
    },
    Relaunch {
        activity: Binder,
        configuration: Box<MergedConfiguration>,
        window: ActivityWindowInfo,
        /// What of the configuration changed, in the bits of `ActivityInfo`.
        changes: i32,
        keeps_window: bool,
        display: i32,
    },
    ActivityConfiguration {
        activity: Binder,
        configuration: Box<Configuration>,
        window: ActivityWindowInfo,
        display: i32,
    },
    Configuration {
        configuration: Box<Configuration>,
        device: i32,
    },
}

impl TransactionItem {
    fn class(&self) -> &'static str {
        match self {
            Self::Launch(_) => "LaunchActivityItem",
            Self::Resume { .. } => "ResumeActivityItem",
            Self::Pause { .. } => "PauseActivityItem",
            Self::Stop { .. } => "StopActivityItem",
            Self::Destroy { .. } => "DestroyActivityItem",
            Self::Results { .. } => "ActivityResultItem",
            Self::NewIntents { .. } => "NewIntentItem",
            Self::TopResumed { .. } => "TopResumedActivityChangeItem",
            Self::Relaunch { .. } => "ActivityRelaunchItem",
            Self::ActivityConfiguration { .. } => "ActivityConfigurationChangeItem",
            Self::Configuration { .. } => "ConfigurationChangeItem",
        }
    }

    fn write(&self, parcel: &mut Writer) {
        match self {
            Self::Launch(launch) => launch.write(parcel),
            Self::Resume {
                activity,
                process_state,
                is_forward,
            } => {
                parcel.binder(Some(activity));
                parcel.i32(*process_state);
                parcel.bool(*is_forward);
                parcel.bool(false);
            }
            Self::Pause {
                activity,
                is_finishing,
            } => {
                parcel.binder(Some(activity));
                parcel.bool(*is_finishing);
                parcel.bool(false);
                parcel.bool(false);
                parcel.bool(false);
            }
            Self::Stop { activity } => parcel.binder(Some(activity)),
            Self::Destroy {
                activity,
                is_finishing,
            } => {
                parcel.binder(Some(activity));
                parcel.bool(*is_finishing);
            }
            Self::Results { activity, results } => {
                parcel.binder(Some(activity));
                parcel.list(results, |parcel, result| {
                    Maybe::<ResultInfo>::write(result, parcel);
                });
            }
            Self::NewIntents {
                activity,
                intents,
                resumes,
            } => {
                parcel.binder(Some(activity));
                parcel.bool(*resumes);
                parcel.list(intents, |parcel, intent| {
                    Maybe::<ReferrerIntent>::write(intent, parcel);
                });
            }
            Self::TopResumed {
                activity,
                is_on_top,
            } => {
                parcel.binder(Some(activity));
                parcel.bool(*is_on_top);
            }
            Self::Relaunch {
                activity,
                configuration,
                window,
                changes,
                keeps_window,
                display,
            } => {
                const NOTHING: i32 = -1;
                parcel.binder(Some(activity));
                parcel.i32(NOTHING);
                parcel.i32(NOTHING);
                parcel.bool(true);
                configuration.write(parcel);
                parcel.bool(true);
                window.write(parcel);
                parcel.i32(*changes);
                parcel.bool(*keeps_window);
                parcel.i32(*display);
            }
            Self::ActivityConfiguration {
                activity,
                configuration,
                window,
                display,
            } => {
                parcel.binder(Some(activity));
                parcel.bool(true);
                configuration.write(parcel);
                parcel.bool(true);
                window.write(parcel);
                parcel.i32(*display);
            }
            Self::Configuration {
                configuration,
                device,
            } => {
                parcel.bool(true);
                configuration.write(parcel);
                parcel.i32(*device);
            }
        }
    }
}

/// The sizes at which an app has other resources.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SizeBuckets {
    pub widths: Vec<i32>,
    pub heights: Vec<i32>,
    pub smallest: Vec<i32>,
    pub layouts: Vec<i32>,
}

impl SizeBuckets {
    const WIDTHS: i32 = 1;
    const HEIGHTS: i32 = 1 << 1;
    const SMALLEST: i32 = 1 << 2;
    const LAYOUTS: i32 = 1 << 3;

    fn parts(&self) -> [(i32, &Vec<i32>); 4] {
        [
            (Self::WIDTHS, &self.widths),
            (Self::HEIGHTS, &self.heights),
            (Self::SMALLEST, &self.smallest),
            (Self::LAYOUTS, &self.layouts),
        ]
    }
}

impl Parcelable for SizeBuckets {
    fn write(&self, parcel: &mut Writer) {
        let parts = self.parts();
        let present = parts.iter().filter(|(_, sizes)| !sizes.is_empty());
        parcel.i32(present.clone().fold(0, |all, (bit, _)| all | bit));
        for (_, sizes) in present {
            parcel.list(sizes.iter().copied(), Writer::i32);
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let present = parcel.i32()?;
        let mut sizes = |bit: i32| match present & bit {
            0 => Ok(Vec::new()),
            _ => parcel.list(Reader::i32),
        };
        Ok(Self {
            widths: sizes(Self::WIDTHS)?,
            heights: sizes(Self::HEIGHTS)?,
            smallest: sizes(Self::SMALLEST)?,
            layouts: sizes(Self::LAYOUTS)?,
        })
    }
}

/// Steps an app takes in the lives of its activities.
#[derive(Clone, Debug, Default)]
pub struct ClientTransaction(pub Vec<TransactionItem>);

impl Parcelable for ClientTransaction {
    fn write(&self, parcel: &mut Writer) {
        const PACKAGE: &str = "android.app.servertransaction";
        parcel.list(&self.0, |parcel, item| {
            parcel.string(&format!("{PACKAGE}.{}", item.class()));
            item.write(parcel);
        });
    }

    fn read(_: &mut Reader) -> Result<Self> {
        Err(Error::Parcel)
    }
}
