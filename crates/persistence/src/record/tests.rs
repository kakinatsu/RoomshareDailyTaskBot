use super::tables::*;
use super::*;
use roomshare_application::record::AdjustmentDraft;
use roomshare_dialogue::record::Drafts;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::ShareSplit;
fn key(s: &str) -> RequestKey {
    RequestKey::parse(s).unwrap()
}
fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}
fn seq(n: u64) -> EventSeq {
    EventSeq::new(n).unwrap()
}
fn members() -> Vec<Member> {
    (1..=3)
        .map(|i| {
            Member::new(
                MemberId::parse(&format!("M-{i}")).unwrap(),
                roomshare_domain::member::DisplayName::parse(&format!("利用者{i}")).unwrap(),
                DiscordUserId::parse(&i.to_string()),
                roomshare_domain::member::Participation::Active,
            )
        })
        .collect()
}

#[test]
fn 名前と停止状態は従来のjsonのまま読み書きできる() {
    let body = r#"{"id":"M-2","name":"利用者2","discord_user_id":"2","active":false}"#;
    let member = Member::new(
        member_id("M-2").unwrap(),
        roomshare_domain::member::DisplayName::parse("利用者2").unwrap(),
        DiscordUserId::parse("2"),
        roomshare_domain::member::Participation::Inactive,
    );
    assert_eq!(
        parse::<MemberBody>(body).unwrap().decode(),
        Ok(member.clone())
    );
    assert_eq!(json(&MemberBody::from(&member)), Ok(body.into()));
}

#[test]
fn 保存された名前は空白の補正や不正な値の受け入れをしない() {
    for name in ["", " 利用者 ", "利用\n者", &"名".repeat(33)] {
        let body = MemberBody {
            id: "M-1".into(),
            name: name.into(),
            discord_user_id: "1".into(),
            active: true,
        };
        assert_eq!(body.decode(), Err(invalid()), "{name:?}");
    }
}

#[test]
fn 写した名前のjsonに参加状態がなければ参加中として読む() {
    let body = r#"{"id":"M-1","name":"利用者1","discord_user_id":""}"#;
    assert_eq!(
        parse::<MemberBody>(body).unwrap().decode(),
        Ok(Member::new(
            member_id("M-1").unwrap(),
            roomshare_domain::member::DisplayName::parse("利用者1").unwrap(),
            None,
            roomshare_domain::member::Participation::Active,
        )),
    );
}
fn input() -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        expense_date: String::new(),
        title: "牛乳".into(),
        description: "説明".into(),
        amount: "1000".into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into(), "M-3".into()],
        split: Some(SplitMethod::Share(ShareSplit::Ratio)),
        ratios: [
            ("M-1".into(), "1".into()),
            ("M-2".into(), "2".into()),
            ("M-3".into(), "0.5".into()),
        ]
        .into(),
        amounts: BTreeMap::new(),
    })
}

fn change(cancel: bool) -> Change {
    Change {
        recurring: None,
        settled: false,
        record: RecordKey::parse("record").unwrap(),
        no: RecordNo::new(1).unwrap(),
        original: seq(1),
        previous: seq(2),
        before: roomshare_application::record::calculate(&input(), &members()).unwrap(),
        intent: if cancel {
            ChangeIntent::Cancel
        } else {
            ChangeIntent::Correct
        },
        reason: ReasonInput {
            preset: cancel.then_some(ReasonPreset::Mistake),
            text: if cancel { "誤り" } else { "直す" }.into(),
        },
    }
}
fn adjustment_input() -> RecordForm {
    RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-3".into(),
            amount: "100".into(),
            reason: "理由".into(),
        },
        reference: Some(Reference {
            target: ReferenceTarget::Record(RecordFamily::Expense, RecordNo::new(3).unwrap()),
            original: seq(4),
        }),
    })
}

fn session(guard: DraftGuard) -> FormSession {
    FormSession {
        id: SessionId::parse("abcdefghijklmnopqrstuA").unwrap(),
        guild: GuildId::parse("1").unwrap(),
        actor: DiscordUserId::parse("2").unwrap(),
        channel: ChannelId::parse("3").unwrap(),
        expires: at(600_000),
        definition: Definition::V2,
        guard: Some(guard),
        members: members(),
        input: input(),
        stage: Stage::Ratio,
        allowed_splits: vec![
            SplitMethod::Share(ShareSplit::Equal),
            SplitMethod::Share(ShareSplit::Ratio),
        ],
        change: Some(change(false)),
    }
}

#[test]
fn 分け方を選ぶ前の入力は_空文字で保存し未定義の文字は読まない() {
    let form = RecordForm::Expense(ExpenseForm::default());
    let body = ExpenseInputBody::from(&form);
    assert_eq!(body.split, "");
    assert_eq!(body.decode(), Ok(form));
    for (split, expected) in [("random", Err(invalid())), ("Equal", Err(invalid()))] {
        let body = ExpenseInputBody {
            split: split.into(),
            ..body.clone()
        };
        assert_eq!(body.decode(), expected);
    }
}

#[test]
fn 負担者の入力順と支払者を含む表示順は_別々に読み戻せる() {
    for payer in ["M-3", "M-1"] {
        for method in [
            SplitMethod::Share(ShareSplit::Equal),
            SplitMethod::Share(ShareSplit::Ratio),
            SplitMethod::Amounts,
        ] {
            let f = RecordForm::Expense(ExpenseForm {
                expense_date: String::new(),
                title: "牛乳".into(),
                description: "説明".into(),
                amount: "1000".into(),
                payer: payer.into(),
                participants: vec!["M-2".into(), "M-1".into()],
                split: Some(method),
                ratios: [("M-2".into(), "0.5".into()), ("M-1".into(), "1.5".into())].into(),
                amounts: [("M-2".into(), "0".into()), ("M-1".into(), "1000".into())].into(),
            });
            let p = roomshare_application::record::calculate(&f, &members()).unwrap();
            let (row, people, shares) = ExpenseRow::encode("confirm", &p).unwrap();
            let restored = row.decode(&people, &shares).unwrap();
            assert_eq!(restored, p);
            assert_eq!(restored.input(), p.input());
        }
    }
}
#[test]
fn 保存した負担額が計算し直した額と違えば_保存内容の誤りとして読まない() {
    let p = roomshare_application::record::calculate(&input(), &members()).unwrap();
    let (row, people, mut shares) = ExpenseRow::encode("confirm", &p).unwrap();
    shares[0].share_n = "999".into();
    assert_eq!(row.decode(&people, &shares), Err(invalid()));
}
#[test]
fn 下書きは未検証の入力をそのまま残し_誤った金額も読み戻せる() {
    let mut s = Drafts::default();
    let mut f = input();
    if let RecordForm::Expense(f) = &mut f {
        f.amount = "数字でない".into();
    }
    let d = s.save(&key("draft"), None, f, None, at(10)).unwrap();
    let row = DraftRow::encode(4, Some(&d), None).unwrap();
    assert_eq!(row.draft(&[]), Ok(Some(d)));
}
#[test]
fn 確認を作ったときの記録の名前は_確定の別の名前で置き換えない() {
    let mut s = Drafts::default();
    let d = s.save(&key("draft"), None, input(), None, at(1)).unwrap();
    let record = RecordKey::parse("prepared-record").unwrap();
    let c = s
        .prepare_record(d.guard(), &members(), at(2), || Ok(record.clone()))
        .unwrap();
    let receipt = s
        .confirm(
            c.id().as_str(),
            c.guard(),
            at(3),
            RecordKey::parse("another-record").unwrap(),
            |_| Ok(()),
        )
        .unwrap();
    assert_eq!(receipt.record(), &record);
}
#[test]
fn フォームの準備は保存済みの形と同じに書き_読み戻すと同じ値になる() {
    let s = session(DraftGuard::new(key("adj"), Revision::new(1).unwrap()));
    let body = session_json(&s).unwrap();
    assert_eq!(body, include_str!("golden/session.json"));
    assert_eq!(session_from_json(&body, s.guild, s.actor).unwrap(), s);
    let a = FormSession {
        change: None,
        input: adjustment_input(),
        stage: Stage::Basic,
        definition: Definition::V1,
        guard: None,
        ..s.clone()
    };
    let body = session_json(&a).unwrap();
    assert_eq!(body, include_str!("golden/adjustment-session.json"));
    assert_eq!(session_from_json(&body, a.guild, a.actor).unwrap(), a);
}

#[test]
fn ほかの人の準備や知らない段は使えず_崩れた準備は古い形として扱う() {
    let s = session(DraftGuard::new(key("adj"), Revision::new(1).unwrap()));
    let body = session_json(&s).unwrap();
    let other = DiscordUserId::parse("9").unwrap();
    assert_eq!(
        session_from_json(&body, s.guild, other),
        Err(AppError::Form(FormError::SessionUnavailable))
    );
    let unknown = body.replace("\"stage\":\"ratio\"", "\"stage\":\"other\"");
    assert_eq!(
        session_from_json(&unknown, s.guild, s.actor),
        Err(AppError::Form(FormError::SessionUnavailable))
    );
    for broken in [
        "{".to_string(),
        body.replace("\"channel\":\"3\"", "\"channel\":\"0\""),
        body.replace(
            "\"allowed_splits\":[\"equal\",\"ratio\"]",
            "\"allowed_splits\":[\"other\"]",
        ),
    ] {
        assert_eq!(
            session_from_json(&broken, s.guild, s.actor),
            Err(AppError::Form(FormError::UnsupportedVersion)),
            "{broken}"
        );
    }
}

#[test]
fn 記録の番号は正しい書き方だけを読む() {
    let e3 = (RecordFamily::Expense, RecordNo::new(3).unwrap());
    assert_eq!(parse_record_label("E-3"), Some(e3));
    assert_eq!(record_label(e3.0, e3.1), "E-3");
    assert_eq!(
        parse_record_label("A-12"),
        Some((RecordFamily::Adjustment, RecordNo::new(12).unwrap()))
    );
    for bad in ["E-0", "E-03", "E-", "S-1", "e-3", "E-+3", "E-3 "] {
        assert_eq!(parse_record_label(bad), None, "{bad}");
    }
}

#[test]
fn 公開の投稿の状態を読む() {
    assert_eq!(delivery("pending").unwrap(), Delivery::Pending);
    assert_eq!(delivery("sending").unwrap(), Delivery::Sending);
    assert_eq!(delivery("sent").unwrap(), Delivery::Sent);
    assert_eq!(delivery("failed").unwrap(), Delivery::Failed);
    // 表の CHECK があるので届かない。届けば、公開の投稿の行を読むところで止める。
    assert_eq!(
        delivery("lost").unwrap_err(),
        AppError::Storage(StorageError::InvalidData)
    );
}

#[test]
fn 公開投稿の保存行から確認と台帳番号とメッセージ識別子を復元する() {
    use roomshare_application::ids::ConfirmationId;
    use roomshare_application::ids::MessageId;
    use roomshare_application::post::{Attempts, PostState};
    use roomshare_application::record::delivery::PublicPost;

    for (confirmation, seq, message_id) in [
        ("draft-1-0", 1, Some("42")),
        ("billing:1:2026-12", 2, None),
        ("123", 3, Some("43")),
    ] {
        let row = PublicPostRow {
            confirmation: confirmation.into(),
            seq,
            status: "sent".into(),
            message_id: message_id.map(str::to_owned),
            first_tried: Some(1),
            tried: Some(2),
        };
        let expected = PublicPost {
            confirmation: ConfirmationId::restore(confirmation).unwrap(),
            event_seq: EventSeq::new(seq).unwrap(),
            state: PostState {
                delivery: Delivery::Sent,
                attempts: Some(Attempts {
                    first: Timestamp::from_unix_millis(1).unwrap(),
                    last: Timestamp::from_unix_millis(2).unwrap(),
                }),
            },
            message_id: message_id.map(|value| MessageId::parse(value).unwrap()),
        };
        assert_eq!(row.decode(), Ok(expected));
    }
}

#[test]
fn 公開投稿の保存行に不正な識別子があれば不正な保存内容として扱う() {
    for (confirmation, seq, message_id) in [
        ("", 1, Some("42")),
        ("draft-1-0", 0, Some("42")),
        ("draft-1-0", 1, Some("042")),
    ] {
        assert_eq!(
            PublicPostRow {
                confirmation: confirmation.into(),
                seq,
                status: "sent".into(),
                message_id: message_id.map(str::to_owned),
                first_tried: Some(1),
                tried: Some(2),
            }
            .decode(),
            Err(invalid()),
        );
    }
}

#[test]
fn 記録と終了通知の失敗にはメッセージ識別子を保存しない() {
    use roomshare_application::ids::MessageId;
    use roomshare_application::record::delivery::PostOutcome;

    for (outcome, status, id) in [
        (
            PostOutcome::Sent {
                message_id: MessageId::parse("123"),
            },
            "sent",
            Some("123"),
        ),
        (PostOutcome::Sent { message_id: None }, "sent", None),
        (PostOutcome::Failed, "failed", None),
    ] {
        let (stored_status, stored_id) = super::post_outcome_fields(outcome);
        assert_eq!((stored_status, stored_id.as_deref()), (status, id));
    }
}
