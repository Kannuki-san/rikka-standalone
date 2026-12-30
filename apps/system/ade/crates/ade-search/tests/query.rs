use ade_search::Query;

#[test]
fn words_are_marked_whatever_their_case_width_and_order() {
    let cases: [(&str, &str, &[&str]); 9] = [
        ("lock", "Fix the Lock screen, unlock it", &["Lock", "lock"]),
        ("screen fix", "Fix the lock screen", &["Fix", "screen"]),
        ("数式", "壊れた数式の表示を直す", &["数式"]),
        ("数式　表示", "壊れた数式の表示を直す", &["数式", "表示"]),
        ("vulkan", "Ｖｕｌｋａｎ 1.4", &["Ｖｕｌｋａｎ"]),
        ("ガラス", "ｶﾞﾗｽの背景", &["ｶﾞﾗｽ"]),
        ("ab bc", "xabcx", &["abc"]),
        ("caf", "cafe\u{301} CAFÉ", &["caf", "CAF"]),
        ("  ", "anything", &[]),
    ];
    for (typed, text, expected) in cases {
        let query = Query::new(typed);
        let marked: Vec<&str> = query.marks(text).into_iter().map(|at| &text[at]).collect();
        assert_eq!(marked, expected, "{typed:?} in {text:?}");
        assert!(query.is_in(text), "{typed:?} should be in {text:?}");
    }
}

#[test]
fn every_word_has_to_be_there() {
    let query = Query::new("lock window");
    assert!(!query.is_in("Fix the lock screen"));
    assert!(query.is_in("The window has a lock"));
}

#[test]
fn queries_that_look_for_the_same_are_equal() {
    assert_eq!(Query::new("Lock  lock"), Query::new(" ｌｏｃｋ "));
    assert!(Query::new(" \u{3000} ").is_blank());
}
