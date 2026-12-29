use rikka_android_types::{Host, Intent, IntentFilter, PatternMatcher, Uri};

const VIEW: &str = "android.intent.action.VIEW";
const DEFAULT: &str = "android.intent.category.DEFAULT";
const LITERAL: i32 = 0;
const PREFIX: i32 = 1;
const GLOB: i32 = 2;

fn texts(texts: &[&str]) -> Vec<Option<String>> {
    texts.iter().map(|text| Some((*text).to_owned())).collect()
}

fn viewing(address: &str) -> Intent {
    let mut intent = Intent::new(VIEW);
    intent.data = Some(Uri(address.to_owned()));
    intent
}

fn filter() -> IntentFilter {
    IntentFilter {
        actions: texts(&[VIEW]),
        categories: Some(texts(&[DEFAULT])),
        ..IntentFilter::default()
    }
}

fn of_site(path: Option<(&str, i32)>) -> IntentFilter {
    IntentFilter {
        schemes: Some(texts(&["https"])),
        hosts: vec![Host {
            host: Some("example.org".to_owned()),
            is_wild: false,
            port: -1,
            ..Host::default()
        }],
        paths: path
            .into_iter()
            .map(|(pattern, kind)| PatternMatcher {
                pattern: Some(pattern.to_owned()),
                kind,
                ..PatternMatcher::default()
            })
            .collect(),
        ..filter()
    }
}

#[test]
fn addresses_reach_the_filters_they_fit() {
    let page = "https://Example.org/watch/abc?v=1";
    let cases = [
        (of_site(None), page, true),
        (of_site(None), "https://other.org/watch", false),
        (of_site(None), "http://example.org/watch", false),
        (of_site(Some(("/watch", LITERAL))), page, false),
        (of_site(Some(("/watch", PREFIX))), page, true),
        (of_site(Some(("/w.*/a.c", GLOB))), page, true),
        (of_site(Some(("/w.*/a\\.c", GLOB))), page, false),
        (of_site(Some((".*x*bc", GLOB))), page, true),
        (filter(), page, false),
    ];
    for (filter, address, fits) in cases {
        let quality = filter.quality(&viewing(address), None, true);
        assert_eq!(quality.is_some(), fits, "{address} for {:?}", filter.paths);
    }
}

#[test]
fn the_closer_filter_is_better() {
    let intent = viewing("https://example.org/watch");
    let scheme = IntentFilter {
        hosts: Vec::new(),
        ..of_site(None)
    };
    let qualities = [scheme, of_site(None), of_site(Some(("/w", PREFIX)))]
        .map(|filter| filter.quality(&intent, None, true).unwrap());
    assert!(
        qualities.is_sorted_by(|one, other| one < other),
        "{qualities:?}"
    );
}

#[test]
fn files_reach_those_who_know_their_type() {
    let pictures = |types: &[&str]| IntentFilter {
        types: Some(texts(types)),
        ..filter()
    };
    let intent = viewing("content://media/1");
    let cases = [
        (pictures(&["image/png"]), Some("image/png"), true),
        (pictures(&["image/*"]), Some("image/png"), true),
        (pictures(&["image"]), Some("image/png"), true),
        (pictures(&["*/*"]), Some("image/png"), true),
        (pictures(&["image/png"]), Some("image/*"), true),
        (pictures(&["image/png"]), Some("image/png; q=1"), true),
        (pictures(&["image/jpeg"]), Some("image/png"), false),
        (pictures(&["video/*"]), Some("image/png"), false),
        (pictures(&["image/*"]), None, false),
        (filter(), Some("image/png"), false),
    ];
    for (filter, mime_type, fits) in cases {
        let quality = filter.quality(&intent, mime_type, true);
        assert_eq!(
            quality.is_some(),
            fits,
            "{mime_type:?} for {:?}",
            filter.types
        );
    }
}

#[test]
fn categories_have_to_be_known_and_open() {
    let closed = IntentFilter {
        categories: None,
        ..filter()
    };
    let intent = Intent::new(VIEW);
    assert!(filter().quality(&intent, None, true).is_some());
    assert!(closed.quality(&intent, None, true).is_none());
    assert!(closed.quality(&intent, None, false).is_some());
    let special = Intent::new(VIEW).category("android.intent.category.HOME");
    assert!(filter().quality(&special, None, false).is_none());
    assert!(
        filter()
            .quality(&Intent::new("other"), None, false)
            .is_none()
    );
}
