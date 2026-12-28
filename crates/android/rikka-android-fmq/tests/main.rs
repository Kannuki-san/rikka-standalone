use std::thread;
use std::time::Duration;

use rikka_android_binder::{Parcelable as _, Reader, Writer};
use rikka_android_fmq::{Descriptor, Queue};

#[test]
fn items_wrap_around() {
    let mut writer = Queue::new(1, 5).unwrap();
    let mut reader = Queue::open(writer.descriptor()).unwrap();
    for round in 0..7_u8 {
        assert!(writer.write(&[round, round + 1, round + 2]));
        assert!(!writer.write(&[0; 3]));
        assert_eq!((reader.readable(), reader.writable()), (3, 2));
        let mut read = [0; 3];
        assert!(reader.read(&mut read));
        assert_eq!(read, [round, round + 1, round + 2]);
        assert!(!reader.read(&mut read));
    }
}

#[test]
fn whoever_waits_is_woken() {
    let mut questions = Queue::new(8, 1).unwrap();
    let mut answers = Queue::new(8, 1).unwrap();
    let (heard, told) = (questions.descriptor(), answers.descriptor());
    let other = thread::spawn(move || {
        let mut heard = Queue::open(heard).unwrap();
        let mut told = Queue::open(told).unwrap();
        for _ in 0..1000 {
            let mut question = [0; 8];
            assert!(heard.wait_read(&mut question, None));
            question.reverse();
            assert!(told.wait_write(&question, None));
        }
    });
    for number in 0..1000_u64 {
        assert!(questions.wait_write(&number.to_le_bytes(), None));
        let mut answer = [0; 8];
        assert!(answers.wait_read(&mut answer, None));
        assert_eq!(u64::from_be_bytes(answer), number);
    }
    other.join().unwrap();
    assert!(!answers.wait_read(&mut [0; 8], Some(Duration::from_millis(5))));
}

#[test]
fn descriptions_travel() {
    let mut writer = Queue::new(4, 16).unwrap();
    let mut parcel = Writer::new();
    writer.descriptor().write(&mut parcel);
    let mut reader = Queue::open(Descriptor::read(&mut Reader::from(parcel)).unwrap()).unwrap();
    assert_eq!(reader.capacity(), 64);
    assert!(writer.write(b"abcd"));
    let mut read = [0; 4];
    assert!(reader.read(&mut read));
    assert_eq!(&read, b"abcd");
}
