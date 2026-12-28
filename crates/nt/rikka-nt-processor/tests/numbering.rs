use rikka_nt_processor::{Numbering, PROCESSOR_LIMIT};

#[test]
fn processors_of_an_ordinary_computer_keep_their_numbers() {
    let numbering = Numbering::new(0..12);
    assert!(numbering.is_of_host());
    assert_eq!(numbering.all(), 0xfff);
    assert_eq!(numbering.number(11), Some(11));
    assert_eq!(numbering.number(12), None);
}

#[test]
fn gaps_are_closed() {
    let numbering = Numbering::new([7, 2, 3, 6]);
    assert!(!numbering.is_of_host());
    assert_eq!(numbering.count(), 4);
    assert_eq!(numbering.all(), 0b1111);
    assert_eq!(numbering.hosts(), [2, 3, 6, 7]);
    let numbers = [2, 3, 6, 7, 0].map(|host| numbering.number(host));
    assert_eq!(numbers, [Some(0), Some(1), Some(2), Some(3), None]);
    assert_eq!(numbering.mask([3, 7, 9]), 0b1010);
    assert!(numbering.hosts_in(0b1010).eq([3, 7]));
}

#[test]
fn processors_beyond_a_group_are_left_out() {
    let numbering = Numbering::new(0..128);
    assert_eq!(numbering.count() as usize, PROCESSOR_LIMIT);
    assert_eq!(numbering.all(), u64::MAX);
    assert_eq!(numbering.number(64), None);
    assert_eq!(numbering.mask([1, 65]), 0b10);
}
