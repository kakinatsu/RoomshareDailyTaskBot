//! 記録の中身の規則の試験。
use super::*;
use crate::error::ConfirmationError;
use roomshare_domain::expense::ShareSplit;

fn id(s: &str) -> MemberId {
    MemberId::parse(s).unwrap()
}
fn member(n: u64, active: bool) -> Member {
    Member::new(
        id(&format!("M-{n}")),
        roomshare_domain::member::DisplayName::parse(&format!("人{n}")).unwrap(),
        DiscordUserId::parse(&n.to_string()),
        if active {
            roomshare_domain::member::Participation::Active
        } else {
            roomshare_domain::member::Participation::Inactive
        },
    )
}
fn members() -> Vec<Member> {
    vec![member(1, true), member(2, true), member(3, true)]
}
fn expense(amount: &str, payer: &str, participants: &[&str]) -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        title: "牛乳".into(),
        amount: amount.into(),
        payer: payer.into(),
        participants: participants.iter().map(|s| s.to_string()).collect(),
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    })
}
fn adjustment(amount: &str, reason: &str) -> RecordForm {
    RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: amount.into(),
            reason: reason.into(),
        },
        reference: None,
    })
}
fn preview(input: &RecordForm) -> Preview {
    calculate(input, &members()).unwrap()
}

#[test]
fn 確定した立替を訂正のフォームに戻すと_確かめた値が入力の文字になる() {
    for (split, ratios, amounts, expected_ratios, expected_amounts) in [
        (
            SplitMethod::Share(ShareSplit::Equal),
            vec![],
            vec![],
            vec![],
            vec![],
        ),
        (
            SplitMethod::Share(ShareSplit::Ratio),
            vec![("M-2", "0.50"), ("M-1", "2.500")],
            vec![],
            vec![("M-2", "0.5"), ("M-1", "2.5")],
            vec![],
        ),
        (
            SplitMethod::Amounts,
            vec![],
            vec![("M-2", "0000"), ("M-1", "01000")],
            vec![],
            vec![("M-2", "0"), ("M-1", "1000")],
        ),
    ] {
        let values = |rows: Vec<(&str, &str)>| {
            rows.into_iter()
                .map(|(id, value)| (id.into(), value.into()))
                .collect()
        };
        let form = ExpenseForm {
            expense_date: String::new(),
            title: "牛乳".into(),
            description: "朝食用".into(),
            amount: "01000".into(),
            payer: "M-3".into(),
            participants: vec!["M-2".into(), "M-1".into()],
            split: Some(split),
            ratios: values(ratios),
            amounts: values(amounts),
        };
        let expected = RecordForm::Expense(ExpenseForm {
            amount: "1000".into(),
            ratios: values(expected_ratios),
            amounts: values(expected_amounts),
            ..form.clone()
        });
        assert_eq!(
            calculate(&RecordForm::Expense(form), &members()).map(|p| p.input()),
            Ok(expected),
            "{split:?}"
        );
    }
}

#[test]
fn 確定した残高調整をフォームに戻すと_金額を正規化し参照を保つ() {
    let reference = Some(Reference {
        target: ReferenceTarget::Record(RecordFamily::Expense, RecordNo::new(3).unwrap()),
        original: EventSeq::new(4).unwrap(),
    });
    let input = RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "00100".into(),
            reason: "調整".into(),
        },
        reference: reference.clone(),
    });
    let expected = RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "100".into(),
            reason: "調整".into(),
        },
        reference,
    });
    assert_eq!(
        calculate(&input, &members()).map(|p| p.input()),
        Ok(expected)
    );
}
fn change(before: &RecordForm, intent: ChangeIntent, reason: ReasonInput) -> Change {
    Change {
        recurring: None,
        record: RecordKey::parse("record").unwrap(),
        no: RecordNo::new(1).unwrap(),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before: preview(before),
        settled: false,
        intent,
        reason,
    }
}
fn text(v: &[(MemberId, ExactAmount)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(m, a)| (m.as_str().into(), a.as_rational().to_string()))
        .collect()
}

#[test]
fn 新しい立替は参加中の操作者が支払い_参加中の全員で負担する() {
    let people = vec![member(1, true), member(2, false), member(3, true)];
    let RecordForm::Expense(f) =
        RecordForm::new_expense(&people, DiscordUserId::parse("3").unwrap())
    else {
        panic!("not an expense")
    };
    assert_eq!(f.payer, "M-3");
    assert_eq!(f.participants, ["M-1", "M-3"]);
    assert_eq!(f.split, Some(SplitMethod::Share(ShareSplit::Equal)));
    // 参加していない人が操作しても、支払った人は空のまま（自分で選ぶ）。
    let RecordForm::Expense(f) =
        RecordForm::new_expense(&people, DiscordUserId::parse("2").unwrap())
    else {
        panic!("not an expense")
    };
    assert_eq!(f.payer, "");
}

#[test]
fn 停止中の人も明示すれば支払者と負担者になれる() {
    let people = vec![member(1, true), member(2, false)];
    let input = expense("9", "M-2", &["M-1", "M-2"]);
    assert_eq!(
        calculate(&input, &people).map(|p| text(&p.deltas())),
        Ok(vec![
            ("M-1".into(), "-9/2".into()),
            ("M-2".into(), "9/2".into()),
        ])
    );
}

#[test]
fn 計算で写した名前は名簿を改名しても記録時点のまま残る() {
    let mut people = members();
    let input = expense("9", "M-1", &["M-1", "M-2"]);
    let saved = calculate(&input, &people).unwrap();
    people[0] = Member::new(
        id("M-1"),
        DisplayName::parse("変更後").unwrap(),
        people[0].discord(),
        people[0].participation(),
    );
    assert_eq!(saved.name_of(&id("M-1")), Some("人1"));
    assert_eq!(
        calculate(&input, &people).unwrap().name_of(&id("M-1")),
        Some("変更後")
    );
}

#[test]
fn 計算の結果は候補の名前を写し_支払った人の負担は0のこともある() {
    let p = preview(&expense("900", "M-3", &["M-1", "M-2"]));
    assert_eq!(p.family(), RecordFamily::Expense);
    assert_eq!(p.name_of(&id("M-3")), Some("人3"));
    assert_eq!(p.share_of(&id("M-3")).as_rational().to_string(), "0");
    assert_eq!(p.share_of(&id("M-1")).as_rational().to_string(), "450");
    assert_eq!(
        text(&p.deltas()),
        [
            ("M-1".into(), "-450".into()),
            ("M-2".into(), "-450".into()),
            ("M-3".into(), "900".into())
        ]
    );
    assert_eq!(p.input(), expense("900", "M-3", &["M-1", "M-2"]));
    let missing = calculate(&expense("900", "M-9", &["M-1"]), &members());
    assert!(matches!(missing, Err(AppError::Expense(_))), "{missing:?}");
}

#[test]
fn 名前のない明細は立替でも残高調整でもエラーになる() {
    let mut expense = preview(&expense("9", "M-1", &["M-1", "M-2"]));
    let Preview::Expense { people, .. } = &mut expense else {
        panic!("not an expense")
    };
    people.retain(|p| p.id() != &id("M-2"));

    let mut adjustment = preview(&adjustment("9", "調整"));
    let Preview::Adjustment { people, .. } = &mut adjustment else {
        panic!("not an adjustment")
    };
    people[1] = people[0].clone();

    assert_eq!(
        (expense.expense_lines(), adjustment.adjustment_lines()),
        (
            Err(AppError::Storage(StorageError::InvalidData)),
            Err(AppError::Storage(StorageError::InvalidData)),
        )
    );
}

#[test]
fn 訂正の差は新しい効果から古い効果を引き_取消は今の効果を打ち消す() {
    let before = preview(&expense("900", "M-1", &["M-1", "M-2"]));
    let after = preview(&expense("900", "M-1", &["M-1", "M-3"]));
    assert_eq!(
        text(&change_delta(&before, &after, ChangeIntent::Correct)),
        [
            ("M-1".into(), "0".into()),
            ("M-2".into(), "450".into()),
            ("M-3".into(), "-450".into())
        ]
    );
    assert_eq!(
        text(&change_delta(&before, &after, ChangeIntent::Cancel)),
        [("M-1".into(), "-450".into()), ("M-2".into(), "450".into())]
    );
}

#[test]
fn 訂正と取消は_理由_変えられない項目_変更の有無の順に確かめる() {
    let original = adjustment("100", "貸し借り");
    let mistake = ReasonInput {
        preset: Some(ReasonPreset::Mistake),
        text: "誤登録".into(),
    };
    // 訂正に選択肢の理由は付けられない。理由の誤りは、ほかの誤りより先に見る。
    let bad = change(&original, ChangeIntent::Correct, mistake.clone());
    assert_eq!(
        check_change(&expense("1", "M-1", &["M-1"]), Some(&bad)),
        Err(AppError::Change(ChangeError::InvalidReason))
    );
    let correct = change(&original, ChangeIntent::Correct, ReasonInput::default());
    assert_eq!(
        check_change(&expense("1", "M-1", &["M-1"]), Some(&correct)),
        Err(AppError::Adjustment(AdjustmentError::FixedTerms))
    );
    assert_eq!(
        check_change(&adjustment("0100", "貸し借り"), Some(&correct)),
        Err(AppError::Change(ChangeError::Unchanged))
    );
    assert_eq!(
        check_change(&adjustment("100", "別の理由"), Some(&correct)),
        Ok(())
    );
    // 取消は内容が変わらなくてよい。理由は選択肢と本文の両方が要る。
    let cancel = change(&original, ChangeIntent::Cancel, mistake);
    assert_eq!(check_change(&original, Some(&cancel)), Ok(()));
    let blank = ReasonInput {
        preset: Some(ReasonPreset::Mistake),
        text: " ".into(),
    };
    let cancel = change(&original, ChangeIntent::Cancel, blank);
    assert_eq!(
        check_change(&original, Some(&cancel)),
        Err(AppError::Change(ChangeError::InvalidReason))
    );
    assert_eq!(check_change(&original, None), Ok(()));
}

#[test]
fn 取消の確認は元の記録の今の版を内容にする() {
    let original = expense("900", "M-1", &["M-1", "M-2"]);
    let ch = change(
        &original,
        ChangeIntent::Cancel,
        ReasonInput {
            preset: Some(ReasonPreset::Mistake),
            text: "誤登録".into(),
        },
    );
    let request = RequestKey::parse("req").unwrap();
    let now = Timestamp::from_unix_millis(5).unwrap();
    let c = cancellation(&request, ch.clone(), now).unwrap();
    assert_eq!(c.preview(), &ch.before);
    assert_eq!(c.target(), Some(&ch));
    assert_eq!(c.guard(), &DraftGuard::first(request));
}

#[test]
fn 確定の前の確かめに失敗すると何も変わらない() {
    let mut s = Drafts::default();
    let now = |ms| Timestamp::from_unix_millis(ms).unwrap();
    let d = s
        .save(
            &RequestKey::parse("a").unwrap(),
            None,
            expense("900", "M-1", &["M-1", "M-2"]),
            None,
            now(0),
        )
        .unwrap();
    let c = s.prepare(d.guard(), &members(), now(1)).unwrap();
    let before = s.clone();
    let fresh = RecordKey::parse("fresh").unwrap();
    let refused = s.confirm(c.id().as_str(), d.guard(), now(2), fresh.clone(), |_| {
        Err(AppError::Confirmation(ConfirmationError::CannotCommit))
    });
    assert_eq!(
        refused,
        Err(AppError::Confirmation(ConfirmationError::CannotCommit))
    );
    assert_eq!(s, before);
    let r = s
        .confirm(c.id().as_str(), d.guard(), now(3), fresh, |_| Ok(()))
        .unwrap();
    assert_eq!(r.record().as_str(), "fresh");
    assert_eq!(r.no(), None);
    assert_eq!(r.step(), RecordStep::Registered);
    assert_eq!(s.current(now(3)), None);
}

#[test]
fn 立替日が空のまま確認を出すと_新しい立替は確認を出した日に_訂正は元の立替日にする() {
    // 2026-12-31 23:55 JST
    let now = Timestamp::from_unix_millis(1_798_728_900_000).unwrap();
    let RecordForm::Expense(form) = expense("1000", "M-1", &["M-1", "M-2"]) else {
        panic!("立替の入力")
    };
    let dated = RecordForm::Expense(ExpenseForm {
        expense_date: "2026-12-28".into(),
        ..form
    });
    let prepare = |input: RecordForm, change: Option<Change>| {
        let mut state = Drafts::default();
        let key = RequestKey::parse("draft").unwrap();
        let draft = state.save(&key, None, input, change, now).unwrap();
        state
            .prepare(draft.guard(), &members(), now)
            .map(|c| c.preview().expense_date().map(|on| on.to_string()))
    };
    let correction = change(&dated, ChangeIntent::Correct, ReasonInput::default());
    assert_eq!(
        prepare(expense("1000", "M-1", &["M-1", "M-2"]), None),
        Ok(Some("2026-12-31".into()))
    );
    assert_eq!(
        prepare(
            expense("1200", "M-1", &["M-1", "M-2"]),
            Some(correction.clone())
        ),
        Ok(Some("2026-12-28".into()))
    );
    assert_eq!(
        prepare(expense("1000", "M-1", &["M-1", "M-2"]), Some(correction)),
        Err(ChangeError::Unchanged.into())
    );
}
