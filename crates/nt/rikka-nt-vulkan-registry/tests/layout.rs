use std::collections::HashMap;

use rikka_nt_vulkan_registry::{Layout, Width, layouts};

const COMPILED: &str = include_str!("data/layouts.txt");

fn numbers(text: &str) -> Vec<usize> {
    text.split_whitespace()
        .map(|number| number.parse().unwrap())
        .collect()
}

#[test]
fn structures_lie_as_compilers_lay_them_out() {
    let of = |width| layouts(width).collect::<HashMap<&str, &Layout>>();
    let (narrow, wide) = (of(Width::Narrow), of(Width::Wide));
    let mut differing = Vec::new();
    for line in COMPILED.lines() {
        let (name, numbers_of) = line.split_once(' ').unwrap();
        let (of_narrow, of_wide) = numbers_of.split_once('|').unwrap();
        for (layouts, expected) in [(&narrow, of_narrow), (&wide, of_wide)] {
            let layout = layouts[name];
            let mut found = vec![layout.len];
            found.extend(&layout.offsets);
            if found != numbers(expected) {
                differing.push((name, found, expected));
            }
        }
    }
    assert!(differing.is_empty(), "{differing:#?}");
}
