mod registry;
mod selection;
mod written;

use rikka_vulkan_scanner::{Bindings, Registry, Selected, Selection, bindings};

fn chosen<'a>(extensions: &'a [&'a str], replaced: &'a [&'a str]) -> Selection<'a> {
    Selection {
        version: (1, 4),
        extensions,
        replaced,
    }
}

fn selected(extensions: &[&str], replaced: &[&str]) -> Selected {
    let registry = Registry::khronos().expect("the carried registry reads");
    Selected::of(&registry, &chosen(extensions, replaced)).expect("the selection is known")
}

fn written(extensions: &[&str], replaced: &[&str]) -> Bindings {
    let registry = Registry::khronos().expect("the carried registry reads");
    bindings(&registry, &chosen(extensions, replaced)).expect("the bindings are written")
}
