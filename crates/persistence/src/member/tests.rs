use super::*;

fn row(no: f64, name: &str, discord: &str, active: f64) -> MemberRow {
    MemberRow {
        member_no: no,
        name: name.into(),
        discord_user_id: discord.into(),
        active,
    }
}

#[test]
fn 会計メンバーの行を読む() {
    let m = row(2.0, "ゆき", "1002", 0.0).into_member().unwrap();
    assert_eq!(m.no.get(), 2);
    assert_eq!(m.name.as_str(), "ゆき");
    assert_eq!(m.account.to_string(), "1002");
    assert_eq!(m.participation, Participation::Inactive);
    let m = row(1.0, "なつ", "1001", 1.0).into_member().unwrap();
    assert_eq!(m.participation, Participation::Active);
}

#[test]
fn 形の合わない行は読まない() {
    assert!(row(1.5, "なつ", "1001", 1.0).into_member().is_none());
    assert!(row(0.0, "なつ", "1001", 1.0).into_member().is_none());
    assert!(row(-1.0, "なつ", "1001", 1.0).into_member().is_none());
    assert!(row(1.0, "なつ", "1001", 2.0).into_member().is_none());
    assert!(row(1.0, "", "1001", 1.0).into_member().is_none());
    assert!(row(1.0, "なつ", "01001", 1.0).into_member().is_none());
}

#[test]
fn 会計へ渡す名簿は全員を番号順に渡す() {
    let roster = Roster::new([
        row(2.0, "ゆき", "1002", 0.0).into_member().unwrap(),
        row(1.0, "なつ", "1001", 1.0).into_member().unwrap(),
    ])
    .unwrap();
    let people = accounting(&roster);
    assert_eq!(people.len(), 2);
    assert_eq!(people[0].id().as_str(), "M-1");
    assert_eq!(people[0].name().as_str(), "なつ");
    assert!(people[0].is_active());
    assert_eq!(people[1].id().as_str(), "M-2");
    assert!(!people[1].is_active());
    assert_eq!(people[1].discord().unwrap().to_string(), "1002");
}

#[test]
fn 参加の列は小数を切り捨てて読む() {
    // D1 の CHECK（0 か 1）があるので、実際の行では届かない。届いたときも、整数の列として読む（小数は切り捨てる）。
    let active = |value: f64| {
        row(1.0, "なつ", "1001", value)
            .into_member()
            .map(|m| m.participation)
    };
    assert_eq!(active(1.5), Some(Participation::Active));
    assert_eq!(active(0.5), Some(Participation::Inactive));
    assert_eq!(active(-0.5), Some(Participation::Inactive));
    assert_eq!(active(f64::NAN), Some(Participation::Inactive));
    assert_eq!(active(256.0), None);
}
