use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};

fn ask(request: &str) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dnsproxyd");
    rikka_android_resolver::serve(UnixListener::bind(&path).unwrap()).unwrap();
    let mut program = UnixStream::connect(&path).unwrap();
    program.write_all(request.as_bytes()).unwrap();
    program.write_all(&[0]).unwrap();
    let mut answer = Vec::new();
    program.read_to_end(&mut answer).unwrap();
    answer
}

#[test]
fn addresses_come_with_their_ports() {
    let answer = ask("getaddrinfo 127.0.0.1 80 -1 -1 -1 -1 0");
    assert_eq!(&answer[..4], b"222\0");
    let number = |at: usize| u32::from_be_bytes(*answer[at..].first_chunk().unwrap());
    assert_eq!((number(4), number(12)), (1, 2));
    assert_eq!(number(24), 16);
    assert_eq!(answer[30..36], [0, 80, 127, 0, 0, 1]);
}

#[test]
fn hosts_are_found_by_name() {
    let answer = ask("gethostbyname 0 127.0.0.1 2");
    let mut expected = b"222\0".to_vec();
    expected.extend(10_u32.to_be_bytes());
    expected.extend(b"127.0.0.1\0");
    for number in [0_u32, 2, 4, 4] {
        expected.extend(number.to_be_bytes());
    }
    expected.extend([127, 0, 0, 1]);
    expected.extend(0_u32.to_be_bytes());
    assert_eq!(answer, expected);
}

#[test]
fn what_nobody_understands_fails() {
    assert_eq!(&ask("getaddrinfo half")[..4], b"401\0");
    assert_eq!(&ask("something else")[..4], b"401\0");
}
