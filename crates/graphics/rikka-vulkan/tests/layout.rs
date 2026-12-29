use rikka_vulkan::vk;

macro_rules! layouts {
    ($($name:ident: $len:literal, $alignment:literal;)*) => {
        const LAYOUTS: &[(&str, [usize; 2], [usize; 2])] = &[$((
            stringify!($name),
            [size_of::<vk::$name>(), align_of::<vk::$name>()],
            [$len, $alignment],
        ),)*];
    };
}

include!("data/layouts.rs");

#[test]
fn structures_lie_in_memory_as_the_c_headers_lay_them_out() {
    let wrong: Vec<_> = LAYOUTS
        .iter()
        .filter(|(_, ours, theirs)| ours != theirs)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
