mod matching;

use rikka_android_binder::{Parcelable, Reader, Writer};
use rikka_android_types::{
    ActivityInfo, ApplicationInfo, Bundle, Channels, ComponentName, Configuration, Intent, Name,
    NotificationChannel, NotificationChannelGroup, ParceledList, Rect, ServiceInfo,
    SharedLibraryInfo, SizeBuckets, Uri, Variant, VersionedPackage,
};

fn returned<T: Parcelable>(value: &T) -> T {
    let mut parcel = Writer::new();
    value.write(&mut parcel);
    let mut parcel = Reader::from(parcel);
    let value = T::read(&mut parcel).unwrap();
    assert_eq!(parcel.remaining(), 0);
    value
}

#[test]
fn intents_survive_a_parcel() {
    let mut intent = Intent::new("android.intent.action.VIEW")
        .category("android.intent.category.DEFAULT")
        .component(ComponentName {
            package: "a.b".to_owned(),
            class: "a.b.C".to_owned(),
        });
    intent.data = Some(Uri("https://rikka.sh/x?y#z".to_owned()));
    intent.extras = Some(
        Bundle::new()
            .with("text", Variant::Text("猫".to_owned()))
            .with(
                "inner",
                Variant::Bundle(Bundle::new().with("n", Variant::Int(3))),
            )
            .with(
                "rect",
                Variant::parcelable("android.graphics.Rect", &Rect::of_size(3, 4)),
            ),
    );
    intent.selector = Some(Box::new(Intent::new("inner")));
    let first = returned(&intent);
    let intent = returned(&first);
    assert_eq!(intent.action.as_deref(), Some("android.intent.action.VIEW"));
    assert_eq!(intent.component.unwrap().to_string(), "a.b/a.b.C");
    assert_eq!(intent.selector.unwrap().action.as_deref(), Some("inner"));
    let extras = intent.extras.unwrap();
    assert_eq!(extras.text("text").as_deref(), Some("猫"));
    let Some(Variant::Bundle(inner)) = extras.get("inner") else {
        panic!("{extras:?}");
    };
    assert_eq!(inner.int("n"), Some(3));
    let Some(Variant::Parcelable { class, contents }) = extras.get("rect") else {
        panic!("{extras:?}");
    };
    assert_eq!(class, "android.graphics.Rect");
    let rect = Rect::read(&mut Reader::from(contents.clone())).unwrap();
    assert_eq!((rect.width(), rect.height()), (3, 4));
}

#[test]
fn received_bundle_can_be_extended() {
    let bundle = returned(&Bundle::new().with("a", Variant::Bool(true)));
    let bundle = returned(
        &bundle
            .with("b", Variant::Long(5))
            .with("a", Variant::Bool(false)),
    );
    assert_eq!(bundle.bool("a"), Some(false));
    assert!(matches!(bundle.get("b"), Some(Variant::Long(5))));
    assert!(bundle.get("c").is_none());
}

#[test]
fn addresses_are_taken_apart() {
    for (text, scheme, host, path) in [
        (
            "https://me@rikka.sh:1/a/b?c",
            Some("https"),
            Some("rikka.sh"),
            Some("/a/b"),
        ),
        ("mailto:a@b.c", Some("mailto"), None, Some("a@b.c")),
        ("content://media", Some("content"), Some("media"), Some("")),
        ("nothing", None, None, None),
    ] {
        let uri = Uri(text.to_owned());
        assert_eq!(
            (uri.scheme(), uri.host(), uri.path()),
            (scheme, host, path),
            "{text}"
        );
    }
}

#[test]
fn components_hold_their_application() {
    let mut application = ApplicationInfo::default();
    application.item.package_name = Some("a.b".to_owned());
    application.uid = 10_001;
    application.split_source_dirs = Some(vec![Some("/x".to_owned())]);
    application.requests_raw_storage = Some(true);
    let library = |name: &str, dependencies| SharedLibraryInfo {
        path: Some(format!("/{name}.jar")),
        name: Some(name.to_owned()),
        version: -1,
        declaring_package: VersionedPackage {
            name: Some("android".to_owned()),
            version_code: 0,
        },
        dependencies: Some(dependencies),
        ..SharedLibraryInfo::default()
    };
    let base = library("base", Vec::new());
    application.shared_libraries = Some(vec![Some(library("runner", vec![Some(base)]))]);
    let mut service = ServiceInfo::default();
    service.component.application = application;
    service.component.is_enabled = true;
    service.component.item.name = Some("a.b.S".to_owned());
    service.foreground_service_type = 2;
    let service = returned(&service);
    assert_eq!(service.component.application.uid, 10_001);
    assert_eq!(
        service.component.application.requests_raw_storage,
        Some(true)
    );
    let libraries = &service.component.application.shared_libraries;
    let libraries = libraries.as_ref().unwrap();
    let runner = libraries[0].as_ref().unwrap();
    assert_eq!(runner.path.as_deref(), Some("/runner.jar"));
    let base = runner.dependencies.as_ref().unwrap()[0].as_ref().unwrap();
    assert_eq!(base.name.as_deref(), Some("base"));
    assert!(service.component.is_enabled && !service.component.is_exported);
    assert_eq!(service.foreground_service_type, 2);
    let mut configuration = Configuration::default();
    configuration.window.app_bounds = Some(Rect::of_size(1, 2));
    configuration.grammatical_gender = 1;
    assert_eq!(returned(&configuration).grammatical_gender, 1);
}

#[test]
fn applications_that_are_alike_are_written_once() {
    let [same, other] = ["a.b", "a.c"].map(|name| {
        let mut application = ApplicationInfo::default();
        application.item.package_name = Some(name.to_owned());
        application
    });
    let sent = [&same, &other, &same, &other, &same];
    let mut parcel = Writer::new();
    let mut ends = Vec::new();
    for application in sent {
        application.write(&mut parcel);
        ends.push(parcel.len());
    }
    assert_eq!(ends[2] - ends[1], size_of::<i32>());
    assert_eq!(ends[4] - ends[2], 2 * size_of::<i32>());
    let mut parcel = Reader::from(parcel);
    for application in sent {
        let read = ApplicationInfo::read(&mut parcel).unwrap();
        assert_eq!(read.item.package_name, application.item.package_name);
    }
    assert_eq!(parcel.remaining(), 0);
}

#[test]
fn long_lists_are_fetched_in_parts() {
    let activities: Vec<ActivityInfo> = (0..400)
        .map(|index| {
            let mut activity = ActivityInfo::default();
            activity.component.item.name = Some(format!("Activity{index}"));
            activity
        })
        .collect();
    let mut parcel = Writer::new();
    ParceledList::new("android.content.pm.ActivityInfo", &activities).write(&mut parcel);
    let mut parcel = Reader::from(parcel);
    assert_eq!(parcel.i32().unwrap(), 400);
    assert_eq!(parcel.string().unwrap(), "android.content.pm.ActivityInfo");
    let mut names = Vec::new();
    let mut read = |parcel: &mut Reader| {
        while names.len() < 400 && parcel.bool().unwrap() {
            names.push(
                ActivityInfo::read(parcel)
                    .unwrap()
                    .component
                    .item
                    .name
                    .unwrap(),
            );
        }
        names.len()
    };
    let mut count = read(&mut parcel);
    assert!(count < 400);
    let rest = parcel.binder().unwrap().unwrap();
    while count < 400 {
        let mut data = Writer::new();
        data.i32(count as i32);
        let mut answer = rest.call(1, data).unwrap();
        answer.status().unwrap();
        count = read(&mut answer);
    }
    assert_eq!(names[399], "Activity399");
}

#[test]
fn sizes_with_other_resources_are_read_in_order() {
    let mut parcel = Writer::new();
    parcel.i32(0b1101);
    for sizes in [&[600, 840][..], &[600], &[3]] {
        parcel.list(sizes.iter().copied(), Writer::i32);
    }
    let sizes = SizeBuckets::read(&mut Reader::from(parcel)).unwrap();
    let expected = SizeBuckets {
        widths: vec![600, 840],
        heights: Vec::new(),
        smallest: vec![600],
        layouts: vec![3],
    };
    assert_eq!(sizes, expected);
    assert_eq!(returned(&sizes), sizes);
}

#[test]
fn groups_of_notifications_bring_their_kinds() {
    let named = |name: &str| {
        Some(Name {
            text: Some(name.to_owned()),
        })
    };
    let channel = NotificationChannel {
        identity: named("news"),
        ..NotificationChannel::default()
    };
    for channels in [Vec::new(), vec![channel]] {
        let group = NotificationChannelGroup {
            identity: named("group"),
            channels: Some(Channels(channels)),
            locked_fields: 3,
            ..NotificationChannelGroup::default()
        };
        let back = returned(&group);
        let count = |group: &NotificationChannelGroup| {
            let channels = group.channels.as_ref();
            channels.map(|channels| channels.0.len())
        };
        assert_eq!(count(&back), count(&group));
        assert_eq!(back.locked_fields, 3);
    }
}
