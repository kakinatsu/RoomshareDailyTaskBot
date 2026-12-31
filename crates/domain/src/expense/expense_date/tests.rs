use super::*;

fn at(text: &str) -> Timestamp {
    Timestamp::from_signed_unix_millis(
        chrono::DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp_millis(),
    )
}

#[test]
fn 打たれた立替日は過去も未来も読み_年を省けば今日に最も近い年にする() {
    let cases = [
        ("2026-12-28", "2026-12-31", Some("2026-12-28")),
        ("2026/12/28", "2026-12-31", Some("2026-12-28")),
        (" ２０２６／１２／２８ ", "2026-12-31", Some("2026-12-28")),
        ("2020/1/2", "2026-12-31", Some("2020-01-02")),
        ("2030-01-02", "2026-12-31", Some("2030-01-02")),
        ("12/28", "2026-12-31", Some("2026-12-28")),
        ("12/28", "2027-01-03", Some("2026-12-28")),
        ("1/5", "2026-12-31", Some("2027-01-05")),
        ("2/29", "2027-01-03", Some("2028-02-29")),
        ("", "2026-12-31", None),
        ("昨日", "2026-12-31", None),
        ("12", "2026-12-31", None),
        ("2/30", "2026-12-31", None),
        ("2027-02-29", "2026-12-31", None),
        ("0226-12-28", "2026-12-31", None),
        ("20266-12-28", "2026-12-31", None),
        ("2026-12-28-1", "2026-12-31", None),
    ];
    for (text, today, expected) in cases {
        assert_eq!(
            ExpenseDate::parse_input(text, at(&format!("{today}T12:00:00+09:00")))
                .map(|on| on.to_string()),
            expected.map(String::from),
            "{text} / {today}"
        );
    }
}

#[test]
fn 保存した立替日は決まった書き方だけを読む() {
    for (text, expected) in [
        ("2026-12-28", Some("2026-12-28")),
        ("2026-1-2", None),
        ("2026/12/28", None),
        ("1969-12-31", None),
        ("2100-01-01", None),
        ("+2026-12-28", None),
        ("", None),
    ] {
        assert_eq!(
            ExpenseDate::parse(text).map(|on| on.to_string()),
            expected.map(String::from),
            "{text}"
        );
    }
}

#[test]
fn 立替日と時刻は日本の日付で比べる() {
    let on = ExpenseDate::parse("2026-12-28").unwrap();
    // (時刻, その日, 立替日のほうが後か)
    for (time, day, after) in [
        ("2026-12-27T14:59:59Z", "2026-12-27", true),
        ("2026-12-27T15:00:00Z", "2026-12-28", false),
        ("2026-12-28T14:59:59Z", "2026-12-28", false),
        ("2026-12-28T15:00:00Z", "2026-12-29", false),
    ] {
        assert_eq!(
            (ExpenseDate::day_of(at(time)), on.is_after_day_of(at(time))),
            (ExpenseDate::parse(day), after),
            "{time}"
        );
    }
    assert_eq!(on.start(), Some(at("2026-12-28T00:00:00+09:00")));
}
