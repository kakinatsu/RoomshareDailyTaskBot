use super::*;

fn no(n: u64) -> MemberNo {
    MemberNo::new(n).unwrap()
}

fn user(n: u64) -> DiscordUserId {
    DiscordUserId::parse(&n.to_string()).unwrap()
}

fn name(s: &str) -> DisplayName {
    DisplayName::parse(s).unwrap()
}

fn member(n: u64, display: &str, account: u64, participation: Participation) -> Member {
    Member {
        no: no(n),
        name: name(display),
        account: user(account),
        participation,
    }
}

/// M-3（なつ・参加中）、M-5（みお・参加中）、M-1（たろう・停止中）。
fn roster() -> Roster {
    Roster::new([
        member(3, "なつ", 1003, Participation::Active),
        member(5, "みお", 1005, Participation::Active),
        member(1, "たろう", 1001, Participation::Inactive),
    ])
    .unwrap()
}

fn profile(nick: Option<&str>, global: Option<&str>, username: &str) -> DiscordProfile {
    DiscordProfile {
        nick: nick.map(Into::into),
        global_name: global.map(Into::into),
        username: username.into(),
        bot: false,
    }
}

#[test]
fn member_no_round_trips_through_member_id() {
    assert_eq!(no(6).to_string(), "M-6");
    assert_eq!(no(6).member_id().as_str(), "M-6");
    assert_eq!(MemberNo::parse("M-6"), Some(no(6)));
    for bad in ["M-0", "M-06", "M-", "m-6", "M-6a", "6", "M--6"] {
        assert_eq!(MemberNo::parse(bad), None, "{bad}");
    }
}

#[test]
fn discord_user_id_accepts_snowflakes_only() {
    assert_eq!(
        DiscordUserId::parse("183169128000000000").map(DiscordUserId::get),
        Some(183_169_128_000_000_000)
    );
    for bad in [
        "",
        "0",
        "012",
        "12a",
        "123456789012345678901",
        "99999999999999999999",
    ] {
        assert_eq!(DiscordUserId::parse(bad), None, "{bad}");
    }
}

#[test]
fn roster_rejects_duplicates() {
    assert_eq!(
        Roster::new([
            member(1, "a", 1, Participation::Active),
            member(1, "b", 2, Participation::Active),
        ]),
        Err(RosterError::DuplicateNo(no(1)))
    );
    assert_eq!(
        Roster::new([
            member(1, "a", 1, Participation::Active),
            member(2, "b", 1, Participation::Active),
        ]),
        Err(RosterError::DuplicateAccount(user(1)))
    );
}

#[test]
fn all_includes_inactive_but_active_does_not() {
    let r = roster();
    let all: Vec<_> = r.all().map(|m| m.no).collect();
    let active: Vec<_> = r.active().map(|m| m.no).collect();
    assert_eq!(all, vec![no(1), no(3), no(5)]);
    assert_eq!(active, vec![no(3), no(5)]);
}

/// M-01：飛んだ番号を詰めず、最大の次を振る。
#[test]
fn m01_register_takes_next_number_after_the_largest() {
    let r = roster();
    assert_eq!(
        r.plan_join(Target::User(user(2000))),
        Ok(JoinPlan::NeedsProfile(user(2000)))
    );
    let outcome = r
        .register(user(2000), Some(&profile(None, Some("はな"), "hana")))
        .unwrap();
    let MemberOutcome::Changed(change) = outcome else {
        panic!("expected change")
    };
    assert_eq!(
        change,
        MemberChange::Register(member(6, "はな", 2000, Participation::Active))
    );
    let after = r.apply(&change).unwrap();
    assert_eq!(after.all().count(), 4);
    for m in r.all() {
        assert_eq!(after.get(m.no), Some(m));
    }
    assert_eq!(Roster::default().next_no(), Some(no(1)));
}

#[test]
fn register_rejects_bots_and_people_not_in_the_server() {
    let r = roster();
    let mut bot = profile(None, None, "bot");
    bot.bot = true;
    assert_eq!(
        r.register(user(2000), Some(&bot)),
        Err(MemberError::BotAccount)
    );
    assert_eq!(
        r.register(user(2000), None),
        Err(MemberError::AccountNotInServer(user(2000)))
    );
}

#[test]
fn register_after_a_concurrent_registration_does_not_duplicate() {
    let r = roster();
    assert_eq!(
        r.register(user(1003), Some(&profile(None, None, "natsu"))),
        Ok(MemberOutcome::AlreadyActive(no(3)))
    );
    assert_eq!(
        r.register(user(1001), Some(&profile(None, None, "taro"))),
        Ok(MemberOutcome::Changed(MemberChange::Rejoin(no(1))))
    );
}

/// M-02：再参加は同じ固定IDで、表示名を取り直さない。
#[test]
fn m02_rejoin_keeps_id_and_name() {
    let r = roster();
    for target in [Target::Member(no(1)), Target::User(user(1001))] {
        let Ok(JoinPlan::Decided(MemberOutcome::Changed(change))) = r.plan_join(target) else {
            panic!("expected rejoin")
        };
        assert_eq!(change, MemberChange::Rejoin(no(1)));
        let after = r.apply(&change).unwrap();
        assert_eq!(
            after.get(no(1)),
            Some(&member(1, "たろう", 1001, Participation::Active))
        );
    }
    assert_eq!(
        r.plan_join(Target::Member(no(3))),
        Ok(JoinPlan::Decided(MemberOutcome::AlreadyActive(no(3))))
    );
    assert_eq!(
        r.plan_join(Target::Member(no(9))),
        Err(MemberError::UnknownMember(no(9)))
    );
}

/// M-03：参加中は停止、停止中は変更なし、未登録はエラー。
#[test]
fn m03_leave() {
    let r = roster();
    let reason = LeaveReason::parse("引っ越し").unwrap();
    let outcome = r.leave(Target::User(user(1003)), reason.clone()).unwrap();
    assert_eq!(
        outcome,
        MemberOutcome::Changed(MemberChange::Leave { no: no(3), reason })
    );
    let MemberOutcome::Changed(change) = outcome else {
        unreachable!()
    };
    let after = r.apply(&change).unwrap();
    assert_eq!(
        after.get(no(3)).unwrap().participation,
        Participation::Inactive
    );
    assert_eq!(after.get(no(3)).unwrap().name, name("なつ"));
    assert_eq!(
        after.active().map(|m| m.no).collect::<Vec<_>>(),
        vec![no(5)]
    );
    assert_eq!(after.all().count(), 3);

    assert_eq!(
        r.leave(Target::Member(no(1)), None),
        Ok(MemberOutcome::AlreadyInactive(no(1)))
    );
    assert_eq!(
        r.leave(Target::User(user(42)), None),
        Err(MemberError::NotRegistered(user(42)))
    );
}

#[test]
fn leave_reason_is_optional_and_bounded() {
    assert_eq!(LeaveReason::parse("   "), Ok(None));
    assert_eq!(
        LeaveReason::parse(" 引っ越し ").unwrap().unwrap().as_str(),
        "引っ越し"
    );
    assert_eq!(
        LeaveReason::parse(&"あ".repeat(101)),
        Err(ReasonError::TooLong)
    );
    assert!(LeaveReason::parse(&"あ".repeat(100)).unwrap().is_some());
    assert_eq!(
        LeaveReason::parse("a\nb"),
        Err(ReasonError::ControlCharacter)
    );
}

/// M-06：名前の検証。
#[test]
fn m06_display_name_rules() {
    assert_eq!(name(" なつ ").as_str(), "なつ");
    assert_eq!(DisplayName::parse(""), Err(NameError::Empty));
    assert_eq!(DisplayName::parse("　 "), Err(NameError::Empty));
    assert_eq!(
        DisplayName::parse(&"あ".repeat(33)),
        Err(NameError::TooLong)
    );
    assert_eq!(name(&"あ".repeat(32)).as_str().chars().count(), 32);
    // 絵文字1つ（UTF-16 では2単位）も1文字と数える。
    assert!(DisplayName::parse(&"😀".repeat(32)).is_ok());
    assert_eq!(
        DisplayName::parse("なつ\nみお"),
        Err(NameError::ControlCharacter)
    );
    assert_eq!(
        DisplayName::parse("なつ\tみお"),
        Err(NameError::ControlCharacter)
    );

    let r = roster();
    // 同名は許す。
    assert_eq!(
        r.rename(Target::Member(no(5)), NewName::Given(name("なつ"))),
        Ok(MemberOutcome::Changed(MemberChange::Rename {
            no: no(5),
            from: name("みお"),
            to: name("なつ"),
        }))
    );
    // 空白だけの名前は、改名を判定する前の DisplayName::parse で拒まれる。
    assert_eq!(DisplayName::parse(" "), Err(NameError::Empty));
}

/// M-07：改名で固定ID・参加状態・アカウントは変わらない。停止中の人も改名できる。
#[test]
fn m07_rename_changes_only_the_name() {
    let r = roster();
    let Ok(MemberOutcome::Changed(change)) =
        r.rename(Target::Member(no(1)), NewName::Given(name("山田たろう")))
    else {
        panic!("expected rename")
    };
    let after = r.apply(&change).unwrap();
    assert_eq!(
        after.get(no(1)),
        Some(&member(1, "山田たろう", 1001, Participation::Inactive))
    );
    assert_eq!(
        r.rename(Target::Member(no(1)), NewName::Given(name(" たろう "))),
        Ok(MemberOutcome::SameName(no(1)))
    );
    assert_eq!(
        r.rename(Target::Member(no(1)), NewName::FromDiscord(None)),
        Err(MemberError::NotInServer(no(1)))
    );
    assert_eq!(
        r.rename(Target::Member(no(9)), NewName::Given(name("x"))),
        Err(MemberError::UnknownMember(no(9)))
    );
}

/// M-08：ニックネーム → Discord の表示名 → ユーザー名。
#[test]
fn m08_profile_name_priority() {
    let cases = [
        (
            profile(Some("なっちゃん"), Some("なつ"), "natsu"),
            "なっちゃん",
        ),
        (profile(None, Some("なつ"), "natsu"), "なつ"),
        (profile(None, None, "natsu"), "natsu"),
        (profile(Some("  "), Some("なつ"), "natsu"), "なつ"),
        (profile(Some(""), Some(" "), "natsu"), "natsu"),
    ];
    for (p, expected) in cases {
        assert_eq!(p.display_name(), Ok(name(expected)), "{p:?}");
    }
    let r = roster();
    assert_eq!(
        r.rename(
            Target::User(user(1003)),
            NewName::FromDiscord(Some(&profile(Some("なっちゃん"), None, "natsu")))
        ),
        Ok(MemberOutcome::Changed(MemberChange::Rename {
            no: no(3),
            from: name("なつ"),
            to: name("なっちゃん"),
        }))
    );
}

/// 名簿に当てる変更が、名簿の不変条件（番号とアカウントの重複なし）を壊さない。
#[test]
fn applying_a_change_keeps_the_roster_invariants() {
    let r = roster();
    // 同じ番号での登録。
    assert_eq!(
        r.apply(&MemberChange::Register(member(
            3,
            "べつ",
            2000,
            Participation::Active
        ))),
        Err(RosterError::DuplicateNo(no(3)))
    );
    // 別の番号でも、登録済みのアカウント。
    assert_eq!(
        r.apply(&MemberChange::Register(member(
            6,
            "べつ",
            1003,
            Participation::Active
        ))),
        Err(RosterError::DuplicateAccount(user(1003)))
    );
    // 名簿にいない番号への変更。
    assert_eq!(
        r.apply(&MemberChange::Rejoin(no(9))),
        Err(RosterError::UnknownNo(no(9)))
    );
}
