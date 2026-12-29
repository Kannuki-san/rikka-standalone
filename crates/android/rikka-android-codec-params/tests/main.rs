use rikka_android_codec_params::{Param, params};

#[test]
fn parameters_travel() {
    let sent = [
        Param {
            index: 0xd200_1800,
            words: vec![1920, 1080],
        },
        Param {
            index: 7,
            words: vec![1, 2, 3],
        },
        Param {
            index: 8,
            words: vec![],
        },
    ];
    let blob = Param::blob(&sent);
    assert_eq!(params(&blob), sent);
    assert!(blob.len().is_multiple_of(8));
    assert_eq!(params(&blob[..30]), sent[..1]);
    assert_eq!(params(&[4, 0, 0, 0, 1, 0, 0, 0]), []);
}
