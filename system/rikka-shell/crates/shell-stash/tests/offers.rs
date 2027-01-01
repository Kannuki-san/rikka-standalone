use rikka_ui::{Accept, DragOffer};
use shell_stash::accepts;

fn answered(mimes: &[&str]) -> Option<String> {
    let offer = DragOffer::new(mimes.iter().map(|mime| (*mime).to_owned()));
    accepts(&offer).map(|accept| accept.mime)
}

#[test]
fn only_files_and_pictures_are_accepted() {
    let cat = "application/octet-stream;name=\"cat.jpg\"";
    let cases: [(&[&str], Option<&str>); 7] = [
        (&["text/plain", "text/uri-list"], Some("text/uri-list")),
        (&["text/html", cat], Some(cat)),
        (&["text/html", "image/svg+xml"], Some("image/svg+xml")),
        (&["application/octet-stream;name=\"setup.exe\""], None),
        (&["application/octet-stream"], None),
        (&["text/plain", "text/html"], None),
        (&[], None),
    ];

    for (mimes, expected) in cases {
        assert_eq!(answered(mimes).as_deref(), expected, "{mimes:?}");
    }
}

#[test]
fn files_are_only_ever_copied_and_never_taken_from_the_shell_itself() {
    let offer = DragOffer::new(["text/uri-list".to_owned()]);

    assert_eq!(accepts(&offer), Some(Accept::copy("text/uri-list")));
    assert_eq!(accepts(&offer.ours(true)), None);
}
