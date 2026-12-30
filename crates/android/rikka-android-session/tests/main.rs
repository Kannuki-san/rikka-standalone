use rikka_android_home::{CancelToken, Edition, GoogleServices, Home, Release};
use rikka_android_session::{App, Error, Request, Service, Session};

fn home(folder: &tempfile::TempDir) -> Home {
    Home::new(folder.path().join("home"), folder.path().join("run"))
}

fn app() -> App {
    App {
        package: "org.example".to_owned(),
        label: "Example".to_owned(),
        version: Some("1.0".to_owned()),
        icon: None,
        is_running: true,
        types: vec!["image/png".to_owned()],
        is_translated: false,
        google: None,
    }
}

#[test]
fn requests_reach_the_session_and_answers_come_back() {
    let folder = tempfile::tempdir().unwrap();
    let home = home(&folder);
    let service = Service::bind(home.clone()).unwrap();
    service
        .serve(|request| match request {
            Request::Apps => Ok(serde_json::to_value([app()]).unwrap()),
            Request::Open { package } => Err(format!("{package} is not installed")),
            _ => Ok(serde_json::Value::Null),
        })
        .unwrap();

    let session = Session::new(home.clone());
    assert_eq!(session.apps().unwrap(), [app()]);
    session.uninstall("org.example").unwrap();
    let refused = session.open("org.example").unwrap_err();
    assert!(matches!(refused, Error::Refused(reason) if reason == "org.example is not installed"));
    assert!(Service::bind(home).is_err());
}

#[test]
fn google_services_of_two_kinds_do_not_mix() {
    let folder = tempfile::tempdir().unwrap();
    let home = home(&folder);
    let service = Service::bind(home.clone()).unwrap();
    let store = App {
        google: Some(Edition::Google),
        ..app()
    };
    service
        .serve(move |request| match request {
            Request::Apps => Ok(serde_json::to_value([&store]).unwrap()),
            request => Err(format!("{request:?} was not expected")),
        })
        .unwrap();

    let asset = |name| {
        serde_json::json!({
            "name": name,
            "browser_download_url": "https://example.org",
            "size": 1,
            "digest": "sha256:00",
        })
    };
    let release = serde_json::json!({
        "tag_name": "v1",
        "assets": [
            asset("com.google.android.gms-1.apk"),
            asset("com.android.vending-1.apk"),
        ],
    });
    let microg = GoogleServices::read_release(release.to_string().as_bytes()).unwrap();
    let added = Session::new(home).add_google_services(&microg, &CancelToken::new(), |_| {
        panic!("something is downloaded")
    });
    assert!(matches!(added, Err(Error::OtherEdition)), "{added:?}");
}

#[test]
fn a_session_ends_only_when_nothing_needs_it() {
    let folder = tempfile::tempdir().unwrap();
    let home = home(&folder);
    let service = Service::bind(home.clone()).unwrap();
    assert!(!service.end(|| true).unwrap());
    assert!(home.socket().exists());
    assert!(service.end(|| false).unwrap());
    assert!(!Session::new(home).is_running());
}

#[test]
fn nothing_starts_before_android_is_installed() {
    let folder = tempfile::tempdir().unwrap();
    let home = home(&folder);
    assert!(home.system(&Release::pinned()).is_none());
    assert!(matches!(
        Session::new(home).apps(),
        Err(Error::NotInstalled)
    ));
}
