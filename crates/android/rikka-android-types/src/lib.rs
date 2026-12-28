//! Objects that Android's Java programs and services exchange, laid out in
//! parcels as Android 17 does.

mod activity;
mod bundle;
mod codec;
mod configuration;
mod display;
mod geometry;
mod intent;
mod package;
mod window;
mod writing;

pub use activity::{
    ActivityLaunch, ActivityWindowInfo, CameraCompatibilityInfo, ClientTransaction,
    CompatibilityInfo, ContentProviderHolder,
    ProfilerInfo, ReferrerIntent, ResultInfo, ServiceStart, TransactionItem,
};
pub use bundle::{Bundle, Variant};
pub use codec::{Codec, JavaClass, codecs};
pub use configuration::{Configuration, LocaleList, WindowConfiguration};
pub use display::{
    DisplayInfo, DisplayMode, DisplayShape, FrameRateCategoryRate, HdrCapabilities,
};
pub use geometry::{Point, Rect, Region};
pub use intent::{
    ClipData, ClipDescription, ClipItem, ComponentName, Host, Intent, IntentFilter, PatternMatcher, Uri,
};
pub use package::{
    ActivityInfo, Answer, ApplicationInfo, Attribution, ComponentInfo, FeatureInfo, InstrumentationInfo,
    PackageInfo, PackageItemInfo, ParceledList, PathPermission, PermissionInfo, ProviderInfo,
    ProviderInfoList, ResolveInfo, ServiceInfo, SharedLibraryInfo, Signature, SigningInfo,
    VersionedPackage, WindowLayout,
};
pub use window::{
    ClientWindowFrames, InputChannel, InsetsControls, InsetsSource, InsetsState, LayoutParams,
    MergedConfiguration, NativeSurface, Nowhere, OpenChannel, PrivacyIndicatorBounds,
    SurfaceControl, WindowLayoutResult,
};
pub use writing::{AutofillId, CursorAnchorInfo, EditorInfo, InputBindResult, SurroundingText};
