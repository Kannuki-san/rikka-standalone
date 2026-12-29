use std::collections::BTreeMap;
use std::path::PathBuf;

use rikka_android_aidl::Definitions;

const DEFINITIONS: &str = "aidl";

const KNOWN: [(&str, &str); 67] = [
    (
        "android.window.SizeConfigurationBuckets",
        "::rikka_android_types::SizeBuckets",
    ),
    (
        "android.hardware.HardwareBuffer",
        "::rikka_android_types::HardwareBuffer",
    ),
    ("android.accounts.Account", "::rikka_android_types::Account"),
    (
        "android.accounts.AuthenticatorDescription",
        "::rikka_android_types::AuthenticatorDescription",
    ),
    ("android.os.UserHandle", "::rikka_android_types::UserHandle"),
    (
        "android.content.SyncAdapterType",
        "::rikka_android_types::SyncAdapterType",
    ),
    (
        "android.content.SyncRequest",
        "::rikka_android_types::SyncRequest",
    ),
    (
        "android.content.PeriodicSync",
        "::rikka_android_types::PeriodicSync",
    ),
    (
        "android.content.SyncInfo",
        "::rikka_android_types::SyncInfo",
    ),
    (
        "android.content.SyncResult",
        "::rikka_android_types::SyncResult",
    ),
    (
        "android.webkit.WebViewProviderResponse",
        "::rikka_android_types::WebViewProviderResponse",
    ),
    (
        "android.content.pm.PackageInfoList",
        "::rikka_android_types::ParceledList",
    ),
    (
        "android.content.IntentSender",
        "::rikka_android_types::IntentSender",
    ),
    (
        "android.app.SyncNotedAppOp",
        "::rikka_android_types::NotedOperation",
    ),
    (
        "android.app.AlarmManager.AlarmClockInfo",
        "::rikka_android_types::AlarmClock",
    ),
    (
        "android.app.PendingIntent",
        "::rikka_android_types::IntentTarget",
    ),
    ("android.app.job.JobInfo", "::rikka_android_types::JobInfo"),
    (
        "android.app.job.JobParameters",
        "::rikka_android_types::JobParameters",
    ),
    (
        "android.app.job.JobWorkItem",
        "::rikka_android_types::JobWorkItem",
    ),
    ("android.os.WorkSource", "::rikka_android_types::WorkSource"),
    (
        "android.app.ContentProviderHolder",
        "::rikka_android_types::ContentProviderHolder",
    ),
    (
        "android.app.ProfilerInfo",
        "::rikka_android_types::ProfilerInfo",
    ),
    (
        "android.app.servertransaction.ClientTransaction",
        "::rikka_android_types::ClientTransaction",
    ),
    (
        "android.content.ClipData",
        "::rikka_android_types::ClipData",
    ),
    (
        "android.content.ClipDescription",
        "::rikka_android_types::ClipDescription",
    ),
    (
        "android.content.ComponentName",
        "::rikka_android_types::ComponentName",
    ),
    ("android.content.Intent", "::rikka_android_types::Intent"),
    (
        "android.content.IntentFilter",
        "::rikka_android_types::IntentFilter",
    ),
    (
        "android.content.pm.ActivityInfo",
        "::rikka_android_types::ActivityInfo",
    ),
    (
        "android.content.pm.ApplicationInfo",
        "::rikka_android_types::ApplicationInfo",
    ),
    (
        "android.content.pm.InstrumentationInfo",
        "::rikka_android_types::InstrumentationInfo",
    ),
    (
        "android.content.pm.PackageInfo",
        "::rikka_android_types::PackageInfo",
    ),
    (
        "android.content.pm.ParceledListSlice",
        "::rikka_android_types::ParceledList",
    ),
    (
        "android.content.pm.PermissionInfo",
        "::rikka_android_types::PermissionInfo",
    ),
    (
        "android.content.pm.ProviderInfo",
        "::rikka_android_types::ProviderInfo",
    ),
    (
        "android.content.pm.ProviderInfoList",
        "::rikka_android_types::ProviderInfoList",
    ),
    (
        "android.content.pm.ResolveInfo",
        "::rikka_android_types::ResolveInfo",
    ),
    (
        "android.content.pm.ServiceInfo",
        "::rikka_android_types::ServiceInfo",
    ),
    (
        "android.content.pm.SigningInfo",
        "::rikka_android_types::SigningInfo",
    ),
    (
        "android.content.pm.VersionedPackage",
        "::rikka_android_types::VersionedPackage",
    ),
    (
        "android.content.res.CompatibilityInfo",
        "::rikka_android_types::CompatibilityInfo",
    ),
    (
        "android.content.res.Configuration",
        "::rikka_android_types::Configuration",
    ),
    ("android.graphics.Point", "::rikka_android_types::Point"),
    ("android.graphics.Rect", "::rikka_android_types::Rect"),
    ("android.graphics.Region", "::rikka_android_types::Region"),
    (
        "android.view.InputChannel",
        "::rikka_android_types::InputChannel",
    ),
    (
        "android.view.InsetsSourceControl.Array",
        "::rikka_android_types::InsetsControls",
    ),
    (
        "android.view.InsetsState",
        "::rikka_android_types::InsetsState",
    ),
    (
        "android.view.SurfaceControl",
        "::rikka_android_types::SurfaceControl",
    ),
    (
        "android.view.WindowManager.LayoutParams",
        "::rikka_android_types::LayoutParams",
    ),
    (
        "android.view.WindowRelayoutResult",
        "::rikka_android_types::WindowLayoutResult",
    ),
    (
        "android.view.DisplayInfo",
        "::rikka_android_types::DisplayInfo",
    ),
    ("android.net.Uri", "::rikka_android_types::Uri"),
    (
        "android.hardware.common.fmq.MQDescriptor",
        "::rikka_android_fmq::Descriptor",
    ),
    (
        "android.media.AudioAttributes",
        "::rikka_android_types::AudioAttributes",
    ),
    (
        "android.media.MediaMetadata",
        "::rikka_android_types::MediaMetadata",
    ),
    ("android.media.Rating", "::rikka_android_types::Rating"),
    (
        "android.media.session.MediaController.PlaybackInfo",
        "::rikka_android_types::PlaybackInfo",
    ),
    (
        "android.media.session.PlaybackState",
        "::rikka_android_types::PlaybackState",
    ),
    (
        "android.net.LinkProperties",
        "::rikka_android_types::LinkProperties",
    ),
    ("android.net.Network", "::rikka_android_types::Network"),
    (
        "android.net.NetworkCapabilities",
        "::rikka_android_types::NetworkCapabilities",
    ),
    (
        "android.net.NetworkInfo",
        "::rikka_android_types::NetworkInfo",
    ),
    (
        "android.net.NetworkRequest",
        "::rikka_android_types::NetworkRequest",
    ),
    ("android.os.Bundle", "::rikka_android_types::Bundle"),
    ("android.os.LocaleList", "::rikka_android_types::LocaleList"),
    (
        "android.os.PersistableBundle",
        "::rikka_android_types::Bundle",
    ),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed={DEFINITIONS}");
    let definitions = Definitions::read(DEFINITIONS.as_ref())?;
    let code = definitions.generate(&BTreeMap::from(KNOWN));
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    std::fs::write(out.join("interfaces.rs"), code)?;
    Ok(())
}
