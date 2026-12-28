use rikka_nt_executive::PageMap;

#[test]
fn runs_are_taken_aligned_and_given_back_whole() {
    const PAGES: usize = 200;
    let mut words = vec![u64::MAX; PageMap::words_for(PAGES)];
    let mut map = PageMap::new(&mut words, PAGES);
    assert_eq!(map.take(3, 1), Some(0));
    assert_eq!(map.take(64, 64), Some(64));
    assert_eq!(map.take(5, 1), Some(128));
    assert!(map.claim(3..10));
    assert!(!map.claim(9..12));
    assert_eq!(map.free(), PAGES - 3 - 64 - 5 - 7);

    assert_eq!(map.run_at(3), Some(3..10));
    assert_eq!(map.run_at(4), None);
    assert_eq!(map.give_back(64), Some(64..128));
    assert_eq!(map.give_back(64), None);
    assert_eq!(map.take_within(60, 1, 0..128), Some(10));
    assert_eq!(map.take_within(60, 1, 0..128), None);
}

#[test]
fn every_page_can_be_taken_and_no_more() {
    const PAGES: usize = 130;
    let mut words = vec![0; PageMap::words_for(PAGES)];
    let mut map = PageMap::new(&mut words, PAGES);
    let taken: Vec<_> = std::iter::from_fn(|| map.take(1, 1)).collect();
    assert_eq!(taken, (0..PAGES).collect::<Vec<_>>());
    assert_eq!(map.free(), 0);
    assert_eq!(map.give_back(129), Some(129..130));
    assert_eq!(map.give_back(7), Some(7..8));
    assert_eq!(map.take(2, 1), None);
    assert_eq!(map.take(1, 1), Some(7));
}
