use std::path::Path;

use rikka_nix_edit::Document;
use rikka_nixos_layout::{HEADER, Module, Modules};

const TEMPLATE: &str = "../../../nix/dist/templates/configuration/rikka";

#[test]
fn blank_modules_are_formatted_and_match_the_flake_template() {
    let header: Vec<String> = HEADER.lines().map(|line| format!("# {line}")).collect();
    for module in Module::EVERY {
        let blank = module.blank();
        let first: Vec<&str> = blank.source().lines().take(2).collect();
        assert_eq!(first, header, "{module:?}");
        rikka_test_nixfmt::assert_formatted(blank.source());

        let template = Path::new(TEMPLATE).join(module.file_name());
        let template = std::fs::read_to_string(&template)
            .unwrap_or_else(|error| panic!("{}: {error}", template.display()));
        assert_eq!(blank.source(), template, "{module:?}");
    }
}

#[test]
fn reads_disk_modules_keeps_layout_root() {
    let directory = tempfile::tempdir().expect("a directory");
    assert_eq!(
        Modules::read(directory.path()).expect("it reads"),
        Modules::blank()
    );

    let packages = "{ pkgs, ... }:\n{\n  environment.systemPackages = with pkgs; [ git ];\n}\n";
    std::fs::write(directory.path().join("default.nix"), "{ imports = [ ]; }\n").unwrap();
    std::fs::write(directory.path().join("packages.nix"), packages).unwrap();
    let mut modules = Modules::read(directory.path()).expect("it reads");
    assert_eq!(modules.get(Module::Root), &Module::Root.blank());
    assert_eq!(
        modules.get(Module::Packages),
        &Document::parse(packages).unwrap()
    );

    modules
        .get_mut(Module::Nix)
        .set("nixpkgs.config.allowUnfree", true)
        .unwrap();
    assert_eq!(
        modules
            .get(Module::Nix)
            .get::<bool>("nixpkgs.config.allowUnfree"),
        Ok(Some(true))
    );
    assert_eq!(modules.get(Module::System), &Module::System.blank());
}
