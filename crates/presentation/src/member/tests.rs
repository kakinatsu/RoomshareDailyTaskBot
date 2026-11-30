use super::*;
use roomshare_domain::member::{DisplayName, Participation};
use serde_json::json;

fn data(name: &str, options: Value) -> Value {
    json!({"name": name, "options": options})
}

fn member(n: u64, name: &str, account: &str, participation: Participation) -> Member {
    Member {
        no: MemberNo::new(n).unwrap(),
        name: DisplayName::parse(name).unwrap(),
        account: DiscordUserId::parse(account).unwrap(),
        participation,
    }
}

fn roster() -> Roster {
    Roster::new([
        member(1, "なつ", "1001", Participation::Active),
        member(2, "ゆき", "1002", Participation::Inactive),
    ])
    .unwrap()
}

#[test]
fn コマンドの値を読む() {
    assert_eq!(
        parse(&data("member", json!([{"name":"state","value":"all"}]))),
        Ok(MemberCommand::List(ListState::All))
    );
    assert_eq!(
        parse(&data("member", json!([{"name":"state","value":"other"}]))),
        Ok(MemberCommand::List(ListState::Active))
    );
    assert_eq!(
        parse(&data(
            "member-join",
            json!([{"name":"user","value":"1003"}])
        )),
        Ok(MemberCommand::Change(ChangeCommand::Join(Target::User(
            DiscordUserId::parse("1003").unwrap()
        ))))
    );
    assert_eq!(
        parse(&data(
            "member-rename",
            json!([{"name":"member","value":" M-2 "},{"name":"name","value":""}])
        )),
        Ok(MemberCommand::Change(ChangeCommand::Rename(
            Target::Member(MemberNo::new(2).unwrap()),
            Some(String::new())
        )))
    );
}

#[test]
fn 対象の誤りは理由の誤りより先に答える() {
    let both = data("member-leave", json!([{"name":"reason","value":"a\nb"}]));
    assert_eq!(parse(&both), Err(ja!("member.error.target").into()));
    let reason = data(
        "member-leave",
        json!([{"name":"member","value":"M-1"},{"name":"reason","value":"a\nb"}]),
    );
    assert_eq!(
        parse(&reason),
        Err(ja!("member.error.reason_control").into())
    );
    let format = data("member-join", json!([{"name":"member","value":"M-01"}]));
    assert_eq!(
        parse(&format),
        Err(ja!("member.error.member_format").into())
    );
}

#[test]
fn 一覧の文言() {
    let text = text(Ok(MemberScreen::List {
        roster: roster(),
        state: ListState::All,
    }));
    assert_eq!(
        text,
        format!(
            "{}\n・なつ{}\n\n{}\n・ゆき{}",
            ja!("member.list.active", count = 1),
            ja!("member.id_suffix", id = "M-1"),
            ja!("member.list.inactive", count = 1),
            ja!("member.id_suffix", id = "M-2"),
        )
    );
    assert_eq!(
        super::text(Ok(MemberScreen::List {
            roster: Roster::default(),
            state: ListState::Active
        })),
        ja!("member.none")
    );
}

#[test]
fn 変更の文言は変えた後の名簿の名前を使う() {
    let outcome = MemberOutcome::Changed(MemberChange::Rejoin(MemberNo::new(2).unwrap()));
    let member = format!("ゆき{}", ja!("member.id_suffix", id = "M-2"));
    assert_eq!(
        text(Ok(MemberScreen::Decided {
            before: roster(),
            outcome
        })),
        ja!("member.join.rejoined", member = member)
    );
    assert_eq!(text(Err(MemberFailure::Busy)), ja!("member.error.busy"));
    assert_eq!(
        text(Ok(MemberScreen::Replayed(None))),
        ja!("member.read_failed")
    );
}
