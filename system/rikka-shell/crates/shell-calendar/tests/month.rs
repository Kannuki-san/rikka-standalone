use jiff::civil::{Date, Weekday, date};
use shell_calendar::month;

#[test]
fn weeks_cover_the_month_from_the_first_weekday() {
    use Weekday::{Monday, Saturday, Sunday};
    let cases: [(Date, Weekday, usize, Date, Date); 5] = [
        (
            date(2026, 12, 31),
            Sunday,
            5,
            date(2026, 11, 29),
            date(2027, 1, 2),
        ),
        (
            date(2026, 12, 31),
            Monday,
            5,
            date(2026, 11, 30),
            date(2027, 1, 3),
        ),
        (
            date(2026, 2, 10),
            Sunday,
            4,
            date(2026, 2, 1),
            date(2026, 2, 28),
        ),
        (
            date(2026, 8, 1),
            Sunday,
            6,
            date(2026, 7, 26),
            date(2026, 9, 5),
        ),
        (
            date(2028, 2, 29),
            Saturday,
            5,
            date(2028, 1, 29),
            date(2028, 3, 3),
        ),
    ];
    for (shown, first, rows, begin, end) in cases {
        let weeks = month::weeks(shown, first);
        let days: Vec<Date> = weeks.iter().flatten().copied().collect();
        assert_eq!(weeks.len(), rows, "{shown} from {first:?}");
        assert_eq!(
            (days[0], days[days.len() - 1]),
            (begin, end),
            "{shown} from {first:?}"
        );
        assert!(
            days.windows(2)
                .all(|pair| pair[0].tomorrow().is_ok_and(|next| next == pair[1])),
            "{shown} from {first:?} skips a day"
        );
    }
}

#[test]
fn paging_goes_by_whole_months() {
    let today = date(2026, 12, 31);
    let cases = [
        (0, date(2026, 12, 1)),
        (1, date(2027, 1, 1)),
        (2, date(2027, 2, 1)),
        (-1, date(2026, 11, 1)),
        (-12, date(2025, 12, 1)),
    ];
    for (page, shown) in cases {
        assert_eq!(month::paged(today, page), shown, "page {page}");
    }
}

#[test]
fn a_week_holds_its_day() {
    let cases = [
        (date(2026, 12, 31), Weekday::Sunday, date(2026, 12, 27)),
        (date(2026, 12, 27), Weekday::Sunday, date(2026, 12, 27)),
        (date(2026, 12, 27), Weekday::Monday, date(2026, 12, 21)),
    ];
    for (day, first, begin) in cases {
        let week = month::week(day, first);
        assert_eq!(week[0], begin, "{day} from {first:?}");
        assert!(week.contains(&day), "{day} from {first:?}");
    }
}
