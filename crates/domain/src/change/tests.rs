use super::*;
use RecordFamily::{Adjustment, Expense};

#[test]
fn 今回は請求がなかったは_回に結びついた立替の取消だけで選べる() {
    for (family, recurring, expected) in [
        (Expense, false, Err(ReasonError)),
        (Adjustment, false, Err(ReasonError)),
        (Adjustment, true, Err(ReasonError)),
        (
            Expense,
            true,
            Ok(ChangeReason {
                preset: Some(ReasonPreset::NoCharge),
                text: "今回は請求がなかった".into(),
            }),
        ),
    ] {
        assert_eq!(
            ChangeReason::parse_for(
                family,
                ChangeIntent::Cancel,
                Some(ReasonPreset::NoCharge),
                "今回は請求がなかった",
                recurring
            ),
            expected
        );
    }
}

fn m(n: u64) -> MemberId {
    MemberId::parse(&format!("M-{n}")).unwrap()
}

fn amount(n: i64, d: i64) -> ExactAmount {
    ExactAmount::new(n.into(), d.into()).unwrap()
}

fn parse(
    family: RecordFamily,
    intent: ChangeIntent,
    preset: Option<ReasonPreset>,
    text: &str,
) -> Result<ChangeReason, ReasonError> {
    ChangeReason::parse(family, intent, preset, text)
}

#[test]
fn 訂正の理由は任意で選択肢を選ばない() {
    assert!(parse(Expense, ChangeIntent::Correct, None, "").is_ok());
    assert!(parse(Expense, ChangeIntent::Correct, None, "金額の誤り").is_ok());
    assert_eq!(
        parse(
            Expense,
            ChangeIntent::Correct,
            Some(ReasonPreset::Mistake),
            "x"
        ),
        Err(ReasonError)
    );
}

#[test]
fn 取消には選択肢と本文が要る() {
    let ok = parse(
        Expense,
        ChangeIntent::Cancel,
        Some(ReasonPreset::FullRefund),
        "返金",
    )
    .unwrap();
    assert_eq!(ok.preset(), Some(ReasonPreset::FullRefund));
    assert_eq!(ok.text(), "返金");
    assert_eq!(
        parse(Expense, ChangeIntent::Cancel, None, "x"),
        Err(ReasonError)
    );
    assert_eq!(
        parse(
            Expense,
            ChangeIntent::Cancel,
            Some(ReasonPreset::Other),
            " 　"
        ),
        Err(ReasonError)
    );
}

#[test]
fn 残高調整では全額返金を選べない() {
    assert_eq!(
        parse(
            Adjustment,
            ChangeIntent::Cancel,
            Some(ReasonPreset::FullRefund),
            "x"
        ),
        Err(ReasonError)
    );
    assert!(parse(
        Adjustment,
        ChangeIntent::Cancel,
        Some(ReasonPreset::Mistake),
        "x"
    )
    .is_ok());
}

#[test]
fn 本文は200文字まで() {
    let text = "😀".repeat(REASON_MAX_CHARS);
    assert!(parse(Expense, ChangeIntent::Correct, None, &text).is_ok());
    let longer = format!("{text}a");
    assert_eq!(
        parse(Expense, ChangeIntent::Correct, None, &longer),
        Err(ReasonError)
    );
}

#[test]
fn 理由の境界() {
    // 訂正は本文が空白だけでもよい。
    assert!(parse(Expense, ChangeIntent::Correct, None, " 　").is_ok());
    // 取消でも本文は200文字まで。
    let text = "😀".repeat(REASON_MAX_CHARS);
    assert!(parse(
        Expense,
        ChangeIntent::Cancel,
        Some(ReasonPreset::Other),
        &text
    )
    .is_ok());
    assert_eq!(
        parse(
            Expense,
            ChangeIntent::Cancel,
            Some(ReasonPreset::Other),
            &format!("{text}a")
        ),
        Err(ReasonError)
    );
    // 残高調整の訂正で全額返金を選んでも拒む。
    assert_eq!(
        parse(
            Adjustment,
            ChangeIntent::Correct,
            Some(ReasonPreset::FullRefund),
            ""
        ),
        Err(ReasonError)
    );
}

#[test]
fn 訂正の増減は前を戻して後を足し_外れた人と0の人も残す() {
    let before = BTreeMap::from([(m(1), amount(500, 1)), (m(2), amount(-500, 1))]);
    let after = BTreeMap::from([(m(1), amount(500, 1)), (m(3), amount(-500, 1))]);
    assert_eq!(
        change_delta(&before, After::Corrected(&after)),
        BTreeMap::from([
            (m(1), ExactAmount::zero()),
            (m(2), amount(500, 1)),
            (m(3), amount(-500, 1)),
        ])
    );
}

#[test]
fn 取消の増減は前を戻すだけ() {
    let before = BTreeMap::from([(m(1), amount(2000, 3)), (m(2), amount(-2000, 3))]);
    assert_eq!(
        change_delta(
            &before,
            After::<&BTreeMap<MemberId, ExactAmount>>::Cancelled
        ),
        BTreeMap::from([(m(1), amount(-2000, 3)), (m(2), amount(2000, 3))])
    );
}

#[test]
fn 同じ人が何度出ても足し合わせ_並びはidの文字列順() {
    let before = [(m(2), amount(1, 1)), (m(2), amount(2, 1))];
    let after = [(m(10), amount(3, 1)), (m(10), amount(4, 1))];
    let result = change_delta(
        before.iter().map(|(k, v)| (k, v)),
        After::Corrected(after.iter().map(|(k, v)| (k, v))),
    );
    assert_eq!(
        result.into_iter().collect::<Vec<_>>(),
        vec![(m(10), amount(7, 1)), (m(2), amount(-3, 1))]
    );
}
