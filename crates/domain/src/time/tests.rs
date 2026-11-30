use super::*;

fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}

#[test]
fn unsigned_and_signed_millis_name_the_same_instant() {
    let now = 1_764_000_000_000u64;
    let from_unsigned = at(now);
    let from_signed = Timestamp::from_signed_unix_millis(now as i64);
    assert_eq!(from_unsigned, from_signed);
    assert_eq!(from_unsigned.as_signed_unix_millis(), now as i64);
    assert_eq!(from_unsigned.as_unix_millis(), Some(now));
}

#[test]
fn millis_beyond_i64_are_not_a_time() {
    assert_eq!(Timestamp::from_unix_millis(i64::MAX as u64 + 1), None);
    assert!(Timestamp::from_unix_millis(i64::MAX as u64).is_some());
}

#[test]
fn times_before_1970_have_no_unsigned_form() {
    assert_eq!(
        Timestamp::from_signed_unix_millis(-1).as_unix_millis(),
        None
    );
}

#[test]
fn ten_minute_window_includes_its_start_and_excludes_its_end() {
    let start = at(1_000);
    let ten = Duration::from_minutes(10);
    assert!(start.is_within(start, ten));
    assert!(at(1_000 + 599_999).is_within(start, ten));
    assert!(!at(1_000 + 600_000).is_within(start, ten));
    assert!(!at(999).is_within(start, ten));
}

#[test]
fn window_with_unrepresentable_end_never_closes() {
    let start = Timestamp::from_signed_unix_millis(i64::MAX - 1);
    assert_eq!(start.checked_add(Duration::from_millis(2)), None);
    assert!(Timestamp::from_signed_unix_millis(i64::MAX).is_within(start, Duration::from_millis(2)));
}

#[test]
fn elapsed_time_is_only_defined_forwards() {
    assert_eq!(
        at(5_000).since(at(2_000)),
        Some(Duration::from_millis(3_000))
    );
    assert_eq!(at(2_000).since(at(5_000)), None);
    assert_eq!(Duration::from_hours(24).as_millis(), 86_400_000);
}

#[test]
fn far_windows_are_computed_exactly_not_treated_as_endless() {
    // -10ms + (i64::MAX + 5)ms = i64::MAX - 5ms, which is representable.
    let start = Timestamp::from_signed_unix_millis(-10);
    let length = Duration::from_millis(i64::MAX as u64 + 5);
    assert_eq!(
        start.checked_add(length),
        Some(Timestamp::from_signed_unix_millis(i64::MAX - 5))
    );
    assert!(!Timestamp::from_signed_unix_millis(i64::MAX).is_within(start, length));
}

#[test]
fn elapsed_time_across_the_whole_range_is_exact() {
    let latest = Timestamp::from_signed_unix_millis(i64::MAX);
    let before_1970 = Timestamp::from_signed_unix_millis(-1);
    assert_eq!(
        latest.since(before_1970),
        Some(Duration::from_millis(i64::MAX as u64 + 1))
    );
}

#[test]
fn the_largest_minutes_and_hours_fit_in_millis() {
    assert_eq!(
        Duration::from_minutes(u32::MAX).as_millis(),
        u32::MAX as u64 * 60_000
    );
    assert_eq!(
        Duration::from_hours(u32::MAX).as_millis(),
        u32::MAX as u64 * 3_600_000
    );
}

#[test]
fn jst_datetime_converts_utc_boundary_and_weekday_in_jst() {
    // 2026-11-25 09:00:00 UTC = 2026-11-25 18:00:00 JST (Wed)
    let wed = Timestamp::from_signed_unix_millis(1_795_597_200_000);
    assert_eq!(
        wed.jst_datetime(),
        Some(JstDateTime {
            date: JstDate {
                year: 2026,
                month: 11,
                day: 25,
                weekday: Weekday::Wed,
            },
            hour: 18,
            minute: 0,
        })
    );
    // 2026-11-25 15:00:00 UTC = 2026-11-26 00:00:00 JST (Thu)
    let thu_midnight = Timestamp::from_signed_unix_millis(1_795_618_800_000);
    assert_eq!(
        thu_midnight.jst_datetime(),
        Some(JstDateTime {
            date: JstDate {
                year: 2026,
                month: 11,
                day: 26,
                weekday: Weekday::Thu,
            },
            hour: 0,
            minute: 0,
        })
    );
}
