use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair as _};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rikka_android_home::{Edition, Error, GoogleServices};
use serde_json::{Value, json};

const NUMBER: &[u8] = b"Edabcdefgh";
const NOW: u64 = 2_000_000_000;

fn asset(name: &str, size: u64) -> Value {
    json!({
        "name": name,
        "browser_download_url": format!("https://example.org/{name}"),
        "size": size,
        "digest": "sha256:00",
        "state": "uploaded",
    })
}

#[test]
fn picks_the_plain_packages_of_a_release() {
    let release = json!({
        "tag_name": "v0.3.19.252432",
        "assets": [
            asset("com.android.vending-85222538-hw.apk", 1),
            asset("com.android.vending-85222538.apk", 10),
            asset("com.android.vending-85222538.apk.asc", 1),
            asset("com.google.android.gms-252432038-hw.apk", 1),
            asset("com.google.android.gms-252432038.apk", 100),
            asset("org.microg.gms-252432038-user.apk", 1),
        ],
    });
    let services = GoogleServices::read_release(release.to_string().as_bytes()).unwrap();
    assert_eq!(services.edition, Edition::MicroG);
    assert_eq!(services.version, "0.3.19.252432");
    assert_eq!(services.bytes(), 110);
    assert!(!services.updates("0.3.19.252432 (52fd5d4)"));
    assert!(services.updates("0.3.18.252031"));
}

#[test]
fn a_release_without_one_of_the_packages_is_refused() {
    let release = json!({
        "tag_name": "v1",
        "assets": [asset("com.google.android.gms-1.apk", 1)],
    });
    let read = GoogleServices::read_release(release.to_string().as_bytes());
    assert!(matches!(
        read,
        Err(Error::NotOffered("com.android.vending"))
    ));
}

struct Publisher(Ed25519KeyPair);

impl Publisher {
    fn new(seed: u8) -> Self {
        Self(Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap())
    }

    fn key(&self) -> String {
        STANDARD.encode([NUMBER, self.0.public_key().as_ref()].concat())
    }

    fn sign(&self, catalogue: &Value) -> Vec<u8> {
        let message = catalogue.to_string();
        let signature = self.0.sign(message.as_bytes());
        let signature = STANDARD.encode([NUMBER, signature.as_ref()].concat());
        format!("{message}\n{signature}\n").into_bytes()
    }
}

fn variant(name: &str, abis: &[&str], sizes: &[(&str, u64)]) -> Value {
    let hash = |_: &(&str, u64)| "00".repeat(32);
    json!({
        "versionName": name,
        "channel": "stable",
        "minSdk": 31,
        "abis": abis,
        "apks": sizes.iter().map(|(file, _)| *file).collect::<Vec<_>>(),
        "apkHashes": sizes.iter().map(hash).collect::<Vec<_>>(),
        "apkSizes": sizes.iter().map(|(_, size)| *size).collect::<Vec<_>>(),
    })
}

fn with(mut variant: Value, name: &str, value: impl Into<Value>) -> Value {
    variant[name] = value.into();
    variant
}

fn catalogue(services: Value) -> Value {
    let mut framework = variant("14", &[], &[("base.apk", 1)]);
    framework.as_object_mut().unwrap().remove("abis");
    let store = [("base.apk", 10), ("split_config.x86_64.apk", 20)];
    let both = ["arm64-v8a", "x86_64"];
    json!({
        "time": NOW,
        "packages": {
            "org.example.other": { "variants": {} },
            "com.google.android.gsf": { "variants": { "34": framework } },
            "com.google.android.gms": { "variants": services },
            "com.android.vending": { "variants": { "9": variant("9", &both, &store) } },
        },
    })
}

#[test]
fn the_newest_packages_for_this_computer_are_picked_from_a_catalogue() {
    let publisher = Publisher::new(1);
    let native = [
        ("base.apk", 100),
        ("split_config.x86_64.apk", 200),
        ("split_config.x86.apk", 1_000),
        ("split_config.arm64_v8a.apk", 1_000),
        ("split_config.en.apk", 400),
    ];
    let phone = [("base.apk", 5_000)];
    let x86 = &["x86", "x86_64"];
    let services = json!({
        "9": variant("too old", x86, &phone),
        "10": variant("fitting", x86, &native),
        "11": with(variant("for older ones", x86, &phone), "maxSdk", 34),
        "12": with(variant("in testing", x86, &phone), "channel", "beta"),
        "13": with(
            variant("for another system", x86, &phone),
            "staticDeps",
            vec!["app.grapheneos.gmscompat >= 1011"],
        ),
        "14": variant("for phones", &["arm64-v8a"], &phone),
    });
    let signed = publisher.sign(&catalogue(services));
    let services = GoogleServices::read_catalogue(&signed, &publisher.key()).unwrap();
    assert_eq!(services.edition, Edition::Google);
    assert_eq!(services.version, "fitting");
    assert_eq!(services.bytes(), 1 + 100 + 200 + 400 + 10 + 20);
    assert!(!services.updates("something else"));
}

#[test]
fn packages_for_phones_are_taken_where_there_are_no_others() {
    let publisher = Publisher::new(1);
    let files = [("base.apk", 100), ("split_config.arm64_v8a.apk", 200)];
    let services = json!({ "14": variant("for phones", &["arm64-v8a"], &files) });
    let signed = publisher.sign(&catalogue(services));
    let services = GoogleServices::read_catalogue(&signed, &publisher.key()).unwrap();
    assert_eq!(services.version, "for phones");
    assert_eq!(services.bytes(), 1 + 300 + 10);
}

#[test]
fn catalogues_nobody_vouches_for_are_refused() {
    let publisher = Publisher::new(1);
    let x86 = &["x86_64"];
    let services = |file| json!({ "9": variant("9", x86, &[(file, 1)]) });
    let good = catalogue(services("base.apk"));
    let signed = publisher.sign(&good);
    let changed = String::from_utf8(signed.clone())
        .unwrap()
        .replacen("base.apk", "evil.apk", 1);
    let uneven = with(services("base.apk")["9"].clone(), "apkSizes", vec![1, 2]);
    let cases = [
        ("changed", changed.into_bytes()),
        ("signed by another", Publisher::new(2).sign(&good)),
        ("unsigned", good.to_string().into_bytes()),
        ("empty", Vec::new()),
        ("outdated", publisher.sign(&with(good.clone(), "time", 1))),
        (
            "leaving its folder",
            publisher.sign(&catalogue(services("../../base.apk"))),
        ),
        (
            "with files nobody described",
            publisher.sign(&catalogue(json!({ "9": uneven }))),
        ),
    ];
    assert!(GoogleServices::read_catalogue(&signed, &publisher.key()).is_ok());
    for (case, signed) in cases {
        let read = GoogleServices::read_catalogue(&signed, &publisher.key());
        assert!(matches!(read, Err(Error::Untrusted)), "{case}: {read:?}");
    }
}
