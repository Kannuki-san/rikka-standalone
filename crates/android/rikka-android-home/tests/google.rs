use rikka_android_home::{Error, GoogleServices};
use serde_json::json;

fn asset(name: &str, size: u64) -> serde_json::Value {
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
    let services = GoogleServices::read(release.to_string().as_bytes()).unwrap();
    assert_eq!(services.version, "0.3.19.252432");
    assert_eq!(services.bytes(), 110);
    assert!(services.is_installed(Some("0.3.19.252432 (52fd5d4)")));
    assert!(!services.is_installed(Some("0.3.18.252031")));
    assert!(!services.is_installed(None));
}

#[test]
fn a_release_without_one_of_the_packages_is_refused() {
    let release = json!({
        "tag_name": "v1",
        "assets": [asset("com.google.android.gms-1.apk", 1)],
    });
    let read = GoogleServices::read(release.to_string().as_bytes());
    assert!(matches!(
        read,
        Err(Error::Incomplete("com.android.vending"))
    ));
}
