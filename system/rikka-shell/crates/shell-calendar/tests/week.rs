use jiff::civil::Weekday;
use shell_calendar::Week;

#[test]
fn regions_start_and_rest_on_their_own_days() {
    use Weekday::{Friday, Monday, Saturday, Sunday};
    let cases = [
        ("JP", Sunday, [Saturday, Sunday]),
        ("US", Sunday, [Saturday, Sunday]),
        ("DE", Monday, [Saturday, Sunday]),
        ("EG", Saturday, [Friday, Saturday]),
        ("", Monday, [Saturday, Sunday]),
    ];
    for (region, first, weekend) in cases {
        let week = Week::of_region(region);
        assert_eq!((week.first(), week.days()[0]), (first, first), "{region}");
        let rests: Vec<Weekday> = week
            .days()
            .into_iter()
            .filter(|day| week.rests(*day))
            .collect();
        assert!(
            rests.len() == weekend.len() && weekend.iter().all(|day| rests.contains(day)),
            "{region} rests on {rests:?}"
        );
    }
}

#[test]
fn choosing_the_first_day_keeps_the_weekend() {
    let week = Week::of_region("EG").starting(Weekday::Monday);
    assert_eq!(week.days()[0], Weekday::Monday);
    assert!(week.rests(Weekday::Friday) && !week.rests(Weekday::Sunday));
}
