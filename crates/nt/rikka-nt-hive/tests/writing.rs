use rikka_nt_hive::{Hive, Key, Tree, TreeValue};

fn tree_of(key: &Key<'_>) -> Tree {
    Tree {
        name: key.name().unwrap(),
        class: key.class().unwrap(),
        written: key.written().unwrap(),
        values: key
            .values()
            .unwrap()
            .into_iter()
            .map(|value| TreeValue {
                name: value.name,
                kind: value.kind,
                data: value.data.into_owned(),
            })
            .collect(),
        subkeys: key.subkeys().unwrap().iter().map(tree_of).collect(),
    }
}

fn key(name: String, subkeys: Vec<Tree>) -> Tree {
    let value = |name: &str, len: u32| TreeValue {
        name: name.to_owned(),
        kind: 3,
        data: (0..len).map(|index| index as u8).collect(),
    };
    Tree {
        name,
        class: subkeys.first().map(|_| "class".to_owned()),
        written: 0x1dc_0000_0000,
        values: vec![
            value("", 0),
            value("four", 4),
            value("値", 5),
            value("big", 40_000),
        ],
        subkeys,
    }
}

#[test]
fn written_hives_read_the_same() {
    let many = (0..2500)
        .map(|index| Tree {
            name: format!("KEY{index:05}"),
            ..Tree::default()
        })
        .collect();
    let tree = key(
        "ROOT".to_owned(),
        vec![
            key("Many".to_owned(), many),
            key("設定".to_owned(), Vec::new()),
        ],
    );
    let hive = Hive::new(tree.to_bytes()).unwrap();
    assert_eq!(tree_of(&hive.root().unwrap()), tree);
    let many = hive.root().unwrap().subkey("many").unwrap().unwrap();
    assert!(many.subkey("key01234").unwrap().is_some());
}
