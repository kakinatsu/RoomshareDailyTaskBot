use super::*;
use roomshare_domain::expense::ShareSplit;
use roomshare_domain::member::{DisplayName, Participation};
use roomshare_domain::MemberId;

#[test]
fn 変動型設定は検証した配分と入力の比率を保持し設定額と個別金額は持たない() {
    let members = [Member::new(
        MemberId::parse("M-1").unwrap(),
        DisplayName::parse("なつ").unwrap(),
        None,
        Participation::Active,
    )];
    let schedule = BillingSchedule {
        first_month: BillingMonth::parse("2026-11").unwrap(),
        first_run: FirstRunDate::parse("2026-11-25").unwrap(),
        interval: IntervalMonths::new(1).unwrap(),
    };
    for split in [
        SplitMethod::Share(ShareSplit::Equal),
        SplitMethod::Share(ShareSplit::Ratio),
    ] {
        let expected = ExpenseForm {
            title: "電気代".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into()],
            split: Some(split),
            ratios: [("M-1".into(), "01.00".into())].into(),
            ..ExpenseForm::default()
        };
        let input = ExpenseForm {
            amount: "1200".into(),
            amounts: [("M-1".into(), "1200".into())].into(),
            ..expected.clone()
        };
        assert_eq!(
            VariableTerms::new(schedule, input, &members).map(|terms| terms.form()),
            Ok(expected)
        );
    }
}
