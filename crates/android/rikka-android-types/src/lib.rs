//! Objects that Android's Java programs and services exchange, laid out in
//! parcels as Android 17 does.

mod account;
mod activity;
mod bundle;
mod codec;
mod configuration;
mod display;
mod geometry;
mod hardware_buffer;
mod intent;
mod job;
mod matching;
mod media;
mod network;
mod notification;
mod package;
mod window;
mod writing;

pub use account::{
    Account, AuthenticatorDescription, PeriodicSync, SyncAdapterType, SyncInfo, SyncRequest,
    SyncResult, UserHandle,
};
pub use activity::{
    ActivityLaunch, ActivityWindowInfo, CameraCompatibilityInfo, ClientTransaction,
    CompatibilityInfo, ContentProviderHolder, ProfilerInfo, ReferrerIntent, ResultInfo,
    ServiceStart, SizeBuckets, TransactionItem,
};
pub use bundle::{Bundle, Variant, java_hash};
pub use codec::{Codec, JavaClass, codecs};
pub use configuration::{Configuration, LocaleList, WindowConfiguration};
pub use display::{DisplayInfo, DisplayMode, DisplayShape, FrameRateCategoryRate, HdrCapabilities};
pub use geometry::{Point, Rect, Region};
pub use hardware_buffer::{HardwareBuffer, ImageShape};
pub use intent::{
    ClipData, ClipDescription, ClipItem, ComponentName, Host, Intent, IntentFilter, IntentSender,
    PatternMatcher, Uri, UriPermission,
};
pub use job::{
    AlarmClock, ContentTrigger, GrantedClip, JobInfo, JobParameters, JobWorkItem, WorkSource,
};
pub use media::{MediaMetadata, PlaybackAction, PlaybackInfo, PlaybackState, Rating};
pub use network::{
    LinkAddress, LinkProperties, Message, Network, NetworkCapabilities, NetworkInfo, NetworkRequest,
};
pub use notification::{
    AudioAttributes, Bitmap, Channels, Icon, IntentTarget, Name, Notification, NotificationAction,
    NotificationChannel, NotificationChannelGroup, RemoteInput,
};
pub use package::{
    ActivityInfo, Answer, ApplicationInfo, Attribution, ComponentInfo, FeatureInfo,
    InstrumentationInfo, NotedOperation, PackageInfo, PackageItemInfo, ParceledList,
    PathPermission, PermissionInfo, ProviderInfo, ProviderInfoList, ResolveInfo, ServiceInfo,
    SharedLibraryInfo, Signature, SigningInfo, VersionedPackage, WebViewProviderResponse,
    WindowLayout,
};
pub use window::{
    ClientWindowFrames, InputChannel, InsetsControls, InsetsSource, InsetsState, LayoutParams,
    MergedConfiguration, NativeSurface, Nowhere, OpenChannel, PrivacyIndicatorBounds,
    SurfaceControl, WindowLayoutResult,
};
pub use writing::{AutofillId, CursorAnchorInfo, EditorInfo, InputBindResult, SurroundingText};
