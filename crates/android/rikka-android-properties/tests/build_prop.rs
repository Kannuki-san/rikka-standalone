use rikka_android_properties::Properties;

#[test]
fn first_read_only_value_and_last_other_value_win() {
    let mut properties = Properties::default();
    properties.read("# comment\nro.a=1\nb=1\n c = spaced \nno line\nd=x=y\n");
    properties.read("ro.a=2\nb=2\nb?=3\ne?=4\n");
    for (name, value) in [
        ("ro.a", Some("1")),
        ("b", Some("2")),
        ("c", Some("spaced")),
        ("d", Some("x=y")),
        ("e", Some("4")),
        ("no line", None),
    ] {
        assert_eq!(properties.get(name), value, "{name}");
    }
}

#[test]
fn product_is_derived_from_most_specific_partition() {
    let mut properties = Properties::default();
    properties.read(
        "ro.product.system.brand=Android\nro.product.system.name=generic\n\
         ro.product.product.brand=Rikka\nro.system.product.cpu.abilist=x86_64,arm64-v8a\n\
         ro.product.system.device=pc\nro.build.version.release_or_codename=17\nro.build.id=A\n\
         ro.build.version.incremental=5\nro.build.type=user\nro.build.tags=release-keys\n",
    );
    properties.derive();
    assert_eq!(properties.get("ro.product.brand"), Some("Rikka"));
    assert_eq!(
        properties.get("ro.build.fingerprint"),
        Some("Rikka/generic/pc:17/A/5:user/release-keys"),
    );
    assert_eq!(
        properties.get("ro.product.cpu.abilist"),
        Some("x86_64,arm64-v8a"),
    );
}
