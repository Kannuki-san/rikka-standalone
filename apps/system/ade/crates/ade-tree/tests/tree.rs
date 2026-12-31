use std::path::PathBuf;

use ade_tree::{Entry, Tree};
use ade_watch::Watch;

fn project() -> Tree {
    let mut tree = Tree::new("/project", Watch::disabled());
    tree.opened(
        PathBuf::from("/project"),
        vec![
            Entry::new("src", true),
            Entry::new("Cargo.toml", false),
            Entry::new("README.md", false),
        ],
    );
    tree
}

#[test]
fn moved_folder_keeps_showing_what_it_holds() {
    let mut tree = project();
    let src = PathBuf::from("/project/src");
    let nested = src.join("parts");
    assert_eq!(tree.toggle(&src), Some(src.clone()));
    tree.opened(src.clone(), vec![Entry::new("parts", true)]);
    assert_eq!(tree.toggle(&nested), Some(nested.clone()));
    tree.opened(nested, vec![Entry::new("main.rs", false)]);

    let lib = PathBuf::from("/project/lib");
    tree.moved(&src, &lib);
    tree.opened(PathBuf::from("/project"), vec![Entry::new("lib", true)]);

    let shown: Vec<PathBuf> = tree
        .rows()
        .iter()
        .map(|row| row.path().to_owned())
        .collect();
    assert_eq!(
        shown,
        [lib.clone(), lib.join("parts"), lib.join("parts/main.rs")]
    );
    assert!(!tree.holds(&src));
}

#[test]
fn expanding_folder_reads_it_once() {
    let mut tree = project();
    let src = PathBuf::from("/project/src");
    assert_eq!(tree.toggle(&src), Some(src.clone()));
    assert!(tree.rows().iter().all(|row| row.depth() == 0));

    tree.opened(src.clone(), vec![Entry::new("main.rs", false)]);
    let rows = tree.rows();
    assert_eq!(rows[1].name(), "main.rs");
    assert_eq!(rows[1].depth(), 1);
    assert!(rows[0].is_open());

    assert_eq!(tree.toggle(&src), None, "what is read is not read again");
    assert_eq!(tree.rows().len(), 3);
    assert_eq!(tree.toggle(&src), None);
    assert_eq!(tree.rows().len(), 4);
}
