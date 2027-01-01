//! 下書きから確認・確定までの、記録の中身の規則の試験。
use super::*;
use roomshare_application::error::{ChangeError, ConfirmationError};
use roomshare_application::record::ReasonInput;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::ExpenseForm;
use roomshare_domain::ledger::{RecordNo, RecordStep};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::MemberId;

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
fn preview(input: &RecordForm) -> Preview {
    calculate(input, &members()).unwrap()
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
