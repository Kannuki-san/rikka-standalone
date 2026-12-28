use rikka_clipboard_core::dib::{self, Rgba};
use rikka_clipboard_core::{hdrop, html_format};

#[test]
fn dib_v5_round_trips_straight_alpha() {
    let picture = Rgba {
        width: 2,
        height: 2,
        pixels: vec![
            255, 0, 0, 255, 0, 255, 0, 128, //
            0, 0, 255, 0, 10, 20, 30, 40,
        ],
    };
    let encoded = dib::encode_v5(&picture).unwrap();
    assert_eq!(encoded.len(), 124 + 16);
    assert_eq!(dib::decode(&encoded), Some(picture));
}

#[test]
fn html_tells_where_its_fragment_is() {
    let markup = "<b>日本語</b>";
    let written = html_format::encode(markup);
    assert_eq!(html_format::decode(&written).as_deref(), Some(markup));
    let header = |start: usize| {
        let end = start + 8;
        format!(
            "Version:1.0\nStartHTML:-1\nEndHTML:-1\nStartFragment:{start:04}\nEndFragment:{end:04}\n"
        )
    };
    let start = header(0).len() + "<p>".len();
    let foreign = format!("{}<p><i>x</i></p>", header(start));
    let read = html_format::decode(foreign.as_bytes());
    assert_eq!(read.as_deref(), Some("<i>x</i>"));
    assert_eq!(html_format::decode(b"<i>x</i>"), None);
}

#[test]
fn dropped_files_keep_their_paths() {
    let paths = ["C:\\a b\\ü.txt", "Z:\\home"].map(str::to_owned);
    let written = hdrop::from_paths(&paths).unwrap();
    assert_eq!(hdrop::to_paths(&written), paths);
    assert_eq!(hdrop::from_paths(&[]), None);
}
