use rikka_android_root::Identities;

const NAME: &str = "person";
const USER: u32 = 1234;
const GROUP: u32 = 100;

#[test]
fn person_stands_for_system_and_others_for_apps() {
    let text = "other:1:9\nperson:100000:65536\n";
    let identities = Identities::parse(text, text, NAME, USER, GROUP).unwrap();
    for (numbers, own) in [
        (identities.user_arguments(), "1234"),
        (identities.group_arguments(), "100"),
    ] {
        let extents: Vec<Vec<&str>> = numbers
            .chunks(3)
            .map(|extent| extent.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            extents,
            [
                ["0", "100000", "1000"],
                ["1000", own, "1"],
                ["1001", "101001", "28999"],
                ["50000", "130000", "10000"],
                ["90000", "140000", "10000"],
            ],
        );
    }
}

#[test]
fn ranges_are_found_by_name_or_number() {
    for (text, start) in [
        ("1234:200000:65536", Some("200000")),
        ("person:300000:100\nperson:400000:65536", Some("400000")),
        ("person:300000:100", None),
        ("nobody:300000:65536", None),
        ("person:broken", None),
        ("", None),
    ] {
        let found = Identities::parse(text, text, NAME, USER, GROUP);
        let numbers = found.map(|found| found.user_arguments());
        assert_eq!(
            numbers.as_ref().map(|numbers| numbers[1].as_str()),
            start,
            "{text}"
        );
    }
}
