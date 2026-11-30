use super::*;

fn form() -> AdjustmentForm {
    AdjustmentForm {
        increase: "M-1".into(),
        decrease: "M-2".into(),
        amount: "100".into(),
        reason: "立替の付け忘れ".into(),
    }
}

fn m(n: u64) -> MemberId {
    MemberId::parse(&format!("M-{n}")).unwrap()
}

fn yen(n: i64) -> ExactAmount {
    ExactAmount::new(n.into(), 1.into()).unwrap()
}

#[test]
fn 増やす人は足し_減らす人は引き_合計は0() {
    let a = form().validate().unwrap();
    let lines = a.lines();
    assert_eq!(lines[0].member(), &m(1));
    assert_eq!(lines[0].delta(), &yen(100));
    assert_eq!(lines[1].member(), &m(2));
    assert_eq!(lines[1].delta(), &yen(-100));
    assert!(lines[0].delta().plus(lines[1].delta()).is_zero());
    assert_eq!(a.reason(), "立替の付け忘れ");
}

#[test]
fn 理由は空白だけを拒み_200文字まで() {
    let mut f = form();
    f.reason = " 　".into();
    assert_eq!(f.validate(), Err(AdjustmentInputError::Reason));
    f.reason = "😀".repeat(REASON_MAX_CHARS);
    assert!(f.validate().is_ok());
    f.reason.push('a');
    assert_eq!(f.validate(), Err(AdjustmentInputError::Reason));
}

#[test]
fn 金額は正の整数で100桁まで() {
    let mut f = form();
    for bad in ["0", "-1", "1.5", "", "x"] {
        f.amount = bad.into();
        assert_eq!(f.validate(), Err(AdjustmentInputError::Total), "{bad}");
    }
    f.amount = "9".repeat(100);
    assert!(f.validate().is_ok());
    f.amount.push('9');
    assert_eq!(f.validate(), Err(AdjustmentInputError::Total));
}

#[test]
fn 誤りは理由_人_金額_同じ人の順() {
    let all_bad = AdjustmentForm {
        increase: "x".into(),
        decrease: "x".into(),
        amount: "0".into(),
        reason: String::new(),
    };
    assert_eq!(all_bad.validate(), Err(AdjustmentInputError::Reason));
    let f = AdjustmentForm {
        reason: "r".into(),
        ..all_bad
    };
    assert_eq!(f.validate(), Err(AdjustmentInputError::Member));
    let f = AdjustmentForm {
        increase: "M-1".into(),
        ..f
    };
    assert_eq!(f.validate(), Err(AdjustmentInputError::Member));
    let f = AdjustmentForm {
        decrease: "M-1".into(),
        ..f
    };
    assert_eq!(f.validate(), Err(AdjustmentInputError::Total));
    let f = AdjustmentForm {
        amount: "1".into(),
        ..f
    };
    assert_eq!(f.validate(), Err(AdjustmentInputError::SameMember));
}

#[test]
fn 訂正の比べ方() {
    let before = form().validate().unwrap();
    let mut f = form();
    f.amount = "0100".into();
    assert!(f.validate().unwrap().is_unchanged_from(&before));
    f.reason = "理由だけを直す".into();
    assert!(!f.validate().unwrap().is_unchanged_from(&before));
    let mut f = form();
    f.amount = "101".into();
    assert!(!f.validate().unwrap().is_unchanged_from(&before));
}

#[test]
fn 訂正で人は替えられない() {
    let before = form();
    let mut f = form();
    f.amount = "999".into();
    f.reason = "別".into();
    assert!(f.keeps_people_of(&before));
    f.increase = "M-3".into();
    assert!(!f.keeps_people_of(&before));
    let mut f = form();
    std::mem::swap(&mut f.increase, &mut f.decrease);
    assert!(!f.keeps_people_of(&before));
}
