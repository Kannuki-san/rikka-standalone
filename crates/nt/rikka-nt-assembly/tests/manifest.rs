use rikka_nt_assembly::{Error, Manifest, Version};

const PROGRAM: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Vendor.Program" version="1.2.3.4"/>
  <file name="helper.dll"><windowClass versioned="no">Plain</windowClass></file>
</assembly>"#;

#[test]
fn reads_identity_and_files() {
    let manifest = Manifest::parse(PROGRAM).unwrap();
    assert_eq!(manifest.identity.name, "Vendor.Program");
    assert_eq!(manifest.identity.version, Version([1, 2, 3, 4]));
    assert_eq!(manifest.files[0].name, "helper.dll");
    assert!(!manifest.files[0].classes[0].is_versioned);
}

#[test]
fn refuses_what_is_no_manifest() {
    for text in ["", "<html/>", "not xml"] {
        assert!(matches!(Manifest::parse(text), Err(Error::NoAssembly)));
    }
}

#[test]
fn only_builds_of_the_same_minor_version_stand_in() {
    let version = |text: &str| text.parse::<Version>().unwrap();
    for (present, wanted, satisfies) in [
        ("6.0.26100.9278", "6.0.0.0", true),
        ("5.82.26100.8328", "6.0.0.0", false),
        ("6.1.0.0", "6.0.0.0", false),
        ("6.0.1.0", "6.0.2.0", false),
    ] {
        assert_eq!(
            version(present).satisfies(version(wanted)),
            satisfies,
            "{present} for {wanted}"
        );
    }
    assert!("6.0.0.0.0".parse::<Version>().is_err());
    assert!("six".parse::<Version>().is_err());
}
