use std::fs::{self, File, Permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt as _, chown, symlink};
use std::path::Path;

use rikka_android_cpu::Launch;
use rikka_android_graphics::{HARDWARE, libraries, serve};
use rikka_android_properties::{Area, Properties};
use rikka_android_root::{MEDIA_GROUP, ROOT, SYSTEM, bind_file};
use rikka_android_server::Start;

use crate::Outcome;
use crate::custom::Custom;
use crate::process::{Child, become_user, forget_surroundings, fork};

/// What apps have stored, and the path that had before devices had several
/// users.
const FIRST_USER: &str = "/data/user/0";
const OLD_DATA: &str = "/data/data";
/// Where the files all apps share lie, which the provider of media marks.
const SHARED_FILES: &str = "/data/media/0";
const SHARED_MODE: u32 = 0o2775;
const PROPERTIES: &str = "/dev/__properties__";
const PROPERTIES_LEN: usize = 1 << 20;
/// What the maker of a device and the programs that start it set.
/// The kinds of processors apps may be for, the best one first.
const PROCESSORS: &str = "x86_64,arm64-v8a";
const PROPERTY_VALUES: [(&str, &str); 27] = [
    ("ro.product.cpu.abilist", PROCESSORS),
    ("ro.product.cpu.abilist64", PROCESSORS),
    ("ro.dalvik.vm.isa.arm64", "x86_64"),
    ("ro.dalvik.vm.native.bridge", rikka_android_bridge::LIBRARY),
    ("config.disable_cameraservice", "true"),
    ("fw.revocable_fd", "true"),
    ("ro.product.brand", "Rikka"),
    ("ro.product.device", "rikka"),
    ("ro.product.manufacturer", "Rikka"),
    ("ro.product.model", "Rikka"),
    ("ro.product.name", "rikka"),
    ("media.c2.hal.selection", "aidl"),
    ("ro.vendor.api_level", "202604"),
    ("sys.use_memfd", "true"),
    ("servicemanager.ready", "true"),
    ("sys.boot_completed", "1"),
    ("ro.hardware.egl", "angle"),
    ("ro.hwui.use_vulkan", "true"),
    ("debug.hwui.renderer", "skiavk"),
    ("ro.opengles.version", "196610"),
    ("ro.surface_flinger.running_without_sync_framework", "false"),
    ("dalvik.vm.heapstartsize", "16m"),
    ("dalvik.vm.heapgrowthlimit", "512m"),
    ("dalvik.vm.heapsize", "1g"),
    ("dalvik.vm.heaptargetutilization", "0.5"),
    ("dalvik.vm.heapminfree", "8m"),
    ("dalvik.vm.heapmaxfree", "32m"),
];
const SYSTEM_LIBRARIES: &str = "/system/lib64";
const VENDOR_LIBRARIES: &str = "/vendor/lib64/hw";
const PARTITION_PROPERTIES: [&str; 3] = [
    "/system/build.prop",
    "/system_ext/etc/build.prop",
    "/product/etc/build.prop",
];
const LINKER_CONFIG: &str = "/apex/com.android.runtime/bin/linkerconfig";
const CLASSPATH_TOOL: &str = "/apex/com.android.sdkext/bin/derive_classpath";
/// What a program does when its main function returns, which for an app means
/// that it crashed and still has to tell so.
const BINDER_LIBRARY: &str = "libbinder.so";
const STOP_CALLS: &str = "_ZN7android14IPCThreadState11stopProcessEb";
const CLASSPATHS: &str = "/data/system/environ/classpath";
const FLAGS: &str = "/metadata/aconfig";
const SYSTEM_FOLDERS: [&str; 7] = [
    "/data/dalvik-cache",
    "/data/dalvik-cache/x86_64",
    "/data/system",
    "/data/system/environ",
    "/data/misc",
    "/data/local",
    "/data/local/tmp",
];

/// The parts of Android that stand before any program runs.
pub(crate) struct Android {
    _properties: Area,
    classpaths: Vec<(String, String)>,
}

impl Android {
    pub(crate) fn start(custom: &Custom) -> Outcome<Self> {
        let properties = share_properties(custom)?;
        for folder in SYSTEM_FOLDERS.map(Path::new) {
            fs::create_dir_all(folder)?;
            chown(folder, Some(SYSTEM), Some(SYSTEM))?;
        }
        if let Err(error) = symlink(FIRST_USER, OLD_DATA)
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error.into());
        }
        chown(SHARED_FILES, Some(SYSTEM), Some(MEDIA_GROUP))?;
        fs::set_permissions(SHARED_FILES, Permissions::from_mode(SHARED_MODE))?;
        let mut system = Self {
            _properties: properties,
            classpaths: Vec::new(),
        };
        share_flags()?;
        write_libraries()?;
        system.run_tool(LINKER_CONFIG, &["--target", "/linkerconfig"])?;
        write_foreign_libraries()?;
        system.run_tool(CLASSPATH_TOOL, &[CLASSPATHS])?;
        system.classpaths = read_exports(&fs::read_to_string(CLASSPATHS)?);
        Ok(system)
    }

    fn run_tool(&self, program: &str, arguments: &[&str]) -> Outcome<()> {
        let start = Start {
            user: ROOT,
            groups: Vec::new(),
            program: program.to_owned(),
            arguments: arguments.iter().copied().map(str::to_owned).collect(),
        };
        match self.start_program(&start)?.wait()? {
            0 => Ok(()),
            code => Err(format!("{program} ended with {code}").into()),
        }
    }

    pub(crate) fn start_program(&self, start: &Start) -> io::Result<Child> {
        fork(|| {
            forget_surroundings();
            become_user(start.user, &start.groups)?;
            let mut launch = Launch::new(&start.program)
                .arguments([&start.program])
                .arguments(&start.arguments)
                .without(BINDER_LIBRARY, STOP_CALLS)
                .variable("PATH", "/system/bin")
                .variable("ANDROID_ROOT", "/system")
                .variable("ANDROID_DATA", "/data")
                .variable("ANDROID_STORAGE", "/storage")
                .variable("ANDROID_ART_ROOT", "/apex/com.android.art")
                .variable("ANDROID_I18N_ROOT", "/apex/com.android.i18n")
                .variable("ANDROID_TZDATA_ROOT", "/apex/com.android.tzdata")
                .variable("EXTERNAL_STORAGE", "/sdcard")
                .variable("TMPDIR", "/data/local/tmp");
            for (name, value) in &self.classpaths {
                launch = launch.variable(name, value);
            }
            serve(&mut launch);
            rikka_android_bridge::serve(&mut launch);
            match launch.enter()? {}
        })
    }
}

fn share_properties(custom: &Custom) -> Outcome<Area> {
    let mut properties = Properties::default();
    for file in PARTITION_PROPERTIES {
        properties.read(&fs::read_to_string(file)?);
    }
    properties.derive();
    for (name, value) in PROPERTY_VALUES {
        properties.set(name, value);
    }
    if let Some(zone) = &custom.time_zone {
        properties.set("persist.sys.timezone", zone);
    }
    if let Some(language) = custom.languages.first() {
        properties.set("persist.sys.locale", language);
    }
    for name in ["ro.hardware.vulkan", "ro.hardware.gralloc"] {
        properties.set(name, HARDWARE);
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(PROPERTIES)?;
    file.set_permissions(Permissions::from_mode(0o444))?;
    let mut area = Area::create(&file, PROPERTIES_LEN)?;
    properties.store(&mut area)?;
    Ok(area)
}

/// Puts our libraries where Android looks for those of a device's maker.
fn write_libraries() -> Outcome<()> {
    let folder = Path::new(VENDOR_LIBRARIES);
    fs::create_dir_all(folder)?;
    for library in libraries()? {
        let file = folder.join(&library.name);
        fs::write(&file, library.bytes)?;
        if library.is_replacement {
            replace(&library.name, &file)?;
        }
    }
    Ok(())
}

/// Puts what apps for ARM64 need beside those, and the library that translates
/// them where Android leaves room for it.
fn write_foreign_libraries() -> Outcome<()> {
    let folder = Path::new(rikka_android_bridge::FOLDER);
    fs::create_dir_all(folder)?;
    for file in rikka_android_bridge::files()? {
        fs::write(folder.join(file.name), file.bytes)?;
    }
    let bridge = folder.join(rikka_android_bridge::LIBRARY);
    fs::write(&bridge, rikka_android_bridge::library()?)?;
    let place = Path::new(SYSTEM_LIBRARIES).join(rikka_android_bridge::LIBRARY);
    Ok(bind_file(&bridge, &place)?)
}

/// Lets programs find a file wherever Android has a library of a name.
fn replace(name: &str, file: &Path) -> Outcome<()> {
    let packages = fs::read_dir("/apex")?
        .flatten()
        .map(|package| package.path());
    for folder in packages.chain([Path::new("/system").to_owned()]) {
        let own = folder.join("lib64").join(name);
        if own.exists() {
            bind_file(file, &own)?;
        }
    }
    Ok(())
}

/// Lays the flags of all parts of Android out where programs look for them.
fn share_flags() -> io::Result<()> {
    let folder = Path::new(FLAGS);
    for name in ["maps", "boot"] {
        fs::create_dir_all(folder.join(name))?;
    }
    let partitions = ["system", "system_ext", "product"].map(|name| {
        (
            name.to_owned(),
            Path::new("/").join(name).join("etc/aconfig"),
        )
    });
    let packages = fs::read_dir("/apex")?.flatten().map(|package| {
        let name = package.file_name().to_string_lossy().into_owned();
        (name, package.path().join("etc"))
    });
    for (name, from) in partitions.into_iter().chain(packages) {
        for (file, to) in [
            ("package.map", "maps/{}.package.map"),
            ("flag.map", "maps/{}.flag.map"),
            ("flag.val", "boot/{}.val"),
            ("flag.info", "boot/{}.info"),
        ] {
            let from = from.join(file);
            if from.exists() {
                symlink(from, folder.join(to.replace("{}", &name)))?;
            }
        }
    }
    Ok(())
}

fn read_exports(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.strip_prefix("export ")?.split_once(' '))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}
