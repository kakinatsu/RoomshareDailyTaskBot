use super::*;

#[test]
fn 変動型の配分は均等と比率から作れ個別金額は専用のエラーになる() {
    use crate::expense::{ExpenseForm, ShareSplit, SplitMethod};
    use crate::MemberId;

    for (input, expected) in [
        (SplitMethod::Share(ShareSplit::Equal), Ok(ShareSplit::Equal)),
        (SplitMethod::Share(ShareSplit::Ratio), Ok(ShareSplit::Ratio)),
        (
            SplitMethod::Amounts,
            Err(VariableSplitError::Amounts.into()),
        ),
    ] {
        let form = ExpenseForm {
            title: "電気代".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into()],
            split: Some(input),
            ratios: [("M-1".into(), "1".into())].into(),
            ..ExpenseForm::default()
        };
        assert_eq!(
            form.validate_recurring(&[MemberId::parse("M-1").unwrap()]),
            expected
        );
    }
}

fn schedule(month: &str, date: &str, interval: u32) -> BillingSchedule {
    BillingSchedule {
        first_month: BillingMonth::parse(month).unwrap(),
        first_run: FirstRunDate::parse(date).unwrap(),
        interval: IntervalMonths::new(interval).unwrap(),
    }
}
fn expected(month: &str, last: &str, date: &str) -> ScheduledOccurrence {
    ScheduledOccurrence {
        month: BillingMonth::parse(month).unwrap(),
        last_month: BillingMonth::parse(last).unwrap(),
        at: FirstRunDate::parse(date).unwrap().at(0).unwrap(),
    }
}
#[test]
fn 毎月25日に動く設定は_対象月と予定日を1か月ずつ進める() {
    let s = schedule("2026-11", "2026-10-25", 1);
    for (month, date) in [
        ("2026-11", "2026-10-25"),
        ("2026-12", "2026-11-25"),
        ("2027-01", "2026-12-25"),
    ] {
        assert_eq!(
            s.occurrence(BillingMonth::parse(month).unwrap()),
            Ok(expected(month, month, date))
        );
    }
}
#[test]
fn 月内31日に動く設定は_2月は月末に動き_3月は31日に戻る() {
    let s = schedule("2026-01", "2026-01-31", 1);
    for (month, date) in [("2026-02", "2026-02-28"), ("2026-03", "2026-03-31")] {
        assert_eq!(
            s.occurrence(BillingMonth::parse(month).unwrap()),
            Ok(expected(month, month, date))
        );
    }
}
#[test]
fn 二か月ごとの設定は_回を2か月分として示し_次の回は2か月後になる() {
    let s = schedule("2026-11", "2027-01-10", 2);
    assert_eq!(
        s.occurrence(s.first_month),
        Ok(expected("2026-11", "2026-12", "2027-01-10"))
    );
    let next = s.next(s.first_month).unwrap();
    assert_eq!(
        s.occurrence(next),
        Ok(expected("2027-01", "2027-02", "2027-03-10"))
    );
}
#[test]
fn 年月の月が1桁でも2桁でも同じ対象月として扱う() {
    assert_eq!(
        BillingMonth::parse("2026-1"),
        BillingMonth::parse("2026-01")
    );
}
#[test]
fn 周期が0か13なら_設定を作れない() {
    for interval in [0, 13] {
        assert_eq!(IntervalMonths::new(interval), Err(BillingError::Interval));
    }
}
#[test]
fn 警告は初回予定が前月以前のときだけで_当月の過去日には出さない() {
    let now = FirstRunDate::parse("2026-11-27").unwrap().at(0).unwrap();
    for (date, warning) in [
        ("2026-10-31", true),
        ("2026-11-01", false),
        ("2026-12-01", false),
    ] {
        assert_eq!(
            FirstRunDate::parse(date).unwrap().is_previous_month(now),
            Ok(warning)
        );
    }
}
#[test]
fn 予定時刻の前には処理せず_終了と既存の回を除いて到来済みの全回を返す() {
    let s = schedule("2026-01", "2026-01-31", 1);
    let now = expected("2026-04", "2026-04", "2026-04-30").at;
    assert_eq!(
        s.due(
            now,
            Some(BillingMonth::parse("2026-03").unwrap()),
            &[s.first_month]
        ),
        Ok(vec![
            expected("2026-02", "2026-02", "2026-02-28"),
            expected("2026-03", "2026-03", "2026-03-31")
        ])
    );
    assert_eq!(
        s.due(
            Timestamp::from_signed_unix_millis(
                s.occurrence(s.first_month)
                    .unwrap()
                    .at
                    .as_signed_unix_millis()
                    - 1
            ),
            None,
            &[]
        ),
        Ok(vec![])
    );
}

#[test]
fn 回の状態は有効な立替_登録前の請求なし_取消理由から求める() {
    use crate::change::ReasonPreset;
    for (registered, skipped, cancellation, expected) in [
        (false, false, None, OccurrenceState::Pending),
        (true, false, None, OccurrenceState::Registered),
        (false, true, None, OccurrenceState::NoCharge),
        (
            false,
            false,
            Some(Some(ReasonPreset::NoCharge)),
            OccurrenceState::NoCharge,
        ),
        (
            false,
            false,
            Some(Some(ReasonPreset::Mistake)),
            OccurrenceState::Cancelled,
        ),
        (
            false,
            false,
            Some(Some(ReasonPreset::FullRefund)),
            OccurrenceState::Cancelled,
        ),
        (
            false,
            false,
            Some(Some(ReasonPreset::Other)),
            OccurrenceState::Cancelled,
        ),
        (false, false, Some(None), OccurrenceState::Cancelled),
    ] {
        assert_eq!(
            OccurrenceState::from_records(registered, skipped, cancellation),
            expected
        );
    }
}
