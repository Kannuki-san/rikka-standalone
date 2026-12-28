use rikka_nt_journal::{Change, Journal, Query, Refusal, reason};

const ID: u64 = 77;

fn change(reason: u32, name: &str) -> Change<'_> {
    Change {
        file: 0x1234,
        folder: 0x5678,
        time: 9,
        reason,
        attributes: 0x20,
        name,
    }
}

fn question(start: u64, reasons: u32, only_closed: u32, id: u64) -> Vec<u8> {
    let mut bytes = start.to_le_bytes().to_vec();
    bytes.extend(reasons.to_le_bytes());
    bytes.extend(only_closed.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(id.to_le_bytes());
    bytes
}

fn query(start: u64, reasons: u32, only_closed: u32) -> Query {
    Query::read(&question(start, reasons, only_closed, ID)).unwrap()
}

fn word(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[test]
fn a_record_has_the_layout_of_its_version() {
    let mut journal = Journal::new(ID, 1 << 20);
    journal.add(&change(reason::FILE_CREATE, "a.txt"));
    let answer = journal.read(&query(0, u32::MAX, 0), 4096).unwrap();
    let record = &answer[8..];
    assert_eq!(word(&answer, 0), record.len() as u64);
    assert_eq!(record.len(), 0x48);
    assert_eq!(record[..8], [0x48, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!([word(record, 8), word(record, 0x10)], [0x1234, 0x5678]);
    assert_eq!(record[0x28..0x2c], reason::FILE_CREATE.to_le_bytes());
    assert_eq!(record[0x38..0x40], [10, 0, 0x3c, 0, b'a', 0, b'.', 0]);

    let mut third = question(0, u32::MAX, 0, ID);
    third.extend([2, 0, 3, 0, 0, 0, 0, 0]);
    let third = Query::read(&third).unwrap();
    let answer = journal.read(&third, 4096).unwrap();
    let record = &answer[8..];
    assert_eq!(record[..8], [0x58, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!([word(record, 8), word(record, 0x18)], [0x1234, 0x5678]);
    assert_eq!(record[0x48..0x4c], [10, 0, 0x4c, 0]);
}

#[test]
fn a_reader_goes_on_where_it_stopped() {
    let mut journal = Journal::new(ID, 1 << 20);
    for name in ["one", "two", "three"] {
        journal.add(&change(reason::FILE_CREATE, name));
    }
    let mut start = 0;
    for _ in 0..3 {
        let answer = journal.read(&query(start, u32::MAX, 0), 8 + 0x48).unwrap();
        assert_eq!(answer.len(), 8 + 0x48);
        start = word(&answer, 0);
    }
    let rest = journal.read(&query(start, u32::MAX, 0), 4096).unwrap();
    assert_eq!(rest, start.to_le_bytes());
}

#[test]
fn a_reader_gets_only_what_it_wants() {
    let mut journal = Journal::new(ID, 1 << 20);
    journal.add(&change(reason::FILE_CREATE, "a"));
    journal.add(&change(reason::FILE_CREATE | reason::CLOSE, "a"));
    journal.add(&change(reason::FILE_DELETE | reason::CLOSE, "a"));
    let count = |query: &Query| (journal.read(query, 4096).unwrap().len() - 8) / 0x40;
    assert_eq!(count(&query(0, u32::MAX, 0)), 3);
    assert_eq!(count(&query(0, u32::MAX, 1)), 2);
    assert_eq!(count(&query(0, reason::FILE_DELETE, 0)), 1);
}

#[test]
fn a_journal_forgets_and_says_so() {
    let mut journal = Journal::new(ID, 0x100);
    let numbers: Vec<_> = (0..10)
        .map(|_| journal.add(&change(reason::FILE_CREATE, "a")))
        .collect();
    let read = |start| journal.read(&query(start, u32::MAX, 0), 4096);
    assert_eq!(read(numbers[1]), Err(Refusal::Forgotten));
    assert_eq!(read(0).unwrap().len(), 8 + 4 * 0x40);
    assert_eq!(word(&journal.describe(0x38).unwrap(), 8), numbers[6]);
    assert_eq!(read(1 << 40), Err(Refusal::Invalid));
}

#[test]
fn questions_that_make_no_sense_are_refused() {
    let journal = Journal::new(ID, 0x100);
    let other = Query::read(&question(0, u32::MAX, 0, ID + 1)).unwrap();
    assert_eq!(journal.read(&other, 4096), Err(Refusal::Invalid));
    assert_eq!(Query::read(&[0; 0x20]).map(|_| ()), Err(Refusal::Invalid));
    assert!(journal.describe(0x37).is_none());
    for (room, len) in [(0x38, 0x38), (0x47, 0x40), (0x100, 0x50)] {
        assert_eq!(journal.describe(room).unwrap().len(), len);
    }
}
