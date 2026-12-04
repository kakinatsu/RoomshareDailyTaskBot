use super::*;
use proptest::prelude::*;
use roomshare_domain::expense::ShareSplit;

proptest! {
    #[test]
    fn 正の円は保存用の数字の文字列を往復しても同じ値に戻る(amount in 1u32..=1_000_000_000) {
        let original = PositiveYen::parse_input(&amount.to_string()).unwrap();
        prop_assert_eq!(yen(&original.as_integer().to_string()), Ok(original));
    }

    #[test]
    fn 符号付き有理数は保存用の分子と分母の文字列を往復しても同じ値に戻る(
        numerator in -1_000_000_000i64..=1_000_000_000,
        denominator in 1u32..=1_000_000_000,
    ) {
        let original = ExactAmount::new(numerator.into(), denominator.into()).unwrap();
        let n = original.as_rational().numer().to_string();
        let d = original.as_rational().denom().to_string();
        prop_assert_eq!(exact(&n, &d), Ok(original));
    }
}

#[test]
fn 分け方と理由の選択肢と精算の状態は_保存の文字と往復しても同じ値に戻る() {
    for (value, code) in [
        (SplitMethod::Share(ShareSplit::Equal), "equal"),
        (SplitMethod::Share(ShareSplit::Ratio), "ratio"),
        (SplitMethod::Amounts, "amounts"),
    ] {
        assert_eq!((split(value), parse_split(code)), (code, Some(value)));
        assert_eq!(parse_split(split(value)), Some(value));
    }
    for (value, code) in [
        (ReasonPreset::Mistake, "mistake"),
        (ReasonPreset::FullRefund, "full_refund"),
        (ReasonPreset::Other, "other"),
    ] {
        assert_eq!((reason(value), parse_reason(code)), (code, Some(value)));
        assert_eq!(parse_reason(reason(value)), Some(value));
    }
    for (value, code) in [
        (SettlementStatus::Pending, "pending"),
        (SettlementStatus::Discarded, "discarded"),
        (SettlementStatus::Committed, "committed"),
    ] {
        assert_eq!(
            (settlement(value), parse_settlement(code)),
            (code, Some(value))
        );
        assert_eq!(parse_settlement(settlement(value)), Some(value));
    }
}

#[test]
fn 保存の選択肢は_未定義の文字を読まない() {
    for (code, expected) in [
        ("", None),
        ("Equal", None),
        ("random", None),
        ("equal ", None),
    ] {
        assert_eq!(parse_split(code), expected);
    }
    for (code, expected) in [
        ("", None),
        ("Mistake", None),
        ("unknown", None),
        ("MISTAKE", None),
        (" mistake", None),
    ] {
        assert_eq!(parse_reason(code), expected);
    }
    for (code, expected) in [
        ("", None),
        ("Pending", None),
        ("failed", None),
        ("pending ", None),
    ] {
        assert_eq!(parse_settlement(code), expected);
    }
}

#[test]
fn 保存した分数は_約分済みの十進整数の組だけ読める() {
    for (n, d, expected) in [
        ("2", "3", Ok(ExactAmount::new(2.into(), 3.into()).unwrap())),
        (
            "-2",
            "3",
            Ok(ExactAmount::new((-2).into(), 3.into()).unwrap()),
        ),
        ("0", "1", Ok(ExactAmount::zero())),
        ("4", "6", Err(AccountingError::NonCanonicalAmount)),
        ("1", "-2", Err(AccountingError::InvalidDenominator)),
        ("1", "0", Err(AccountingError::InvalidDenominator)),
        ("0", "2", Err(AccountingError::NonCanonicalAmount)),
        ("-0", "1", Err(AccountingError::NonCanonicalAmount)),
        ("02", "3", Err(AccountingError::NonCanonicalAmount)),
        ("2", "03", Err(AccountingError::NonCanonicalAmount)),
        ("+2", "3", Err(AccountingError::InvalidNumber)),
        ("4.5", "2", Err(AccountingError::InvalidNumber)),
    ] {
        assert_eq!(exact(n, d), expected, "{n}/{d}");
    }
}

#[test]
fn 保存した円は_入力桁数の制限を受けず正の整数だけ読める() {
    let long = "1".repeat(101);
    for (text, expected) in [
        (long.as_str(), PositiveYen::new(long.parse().unwrap())),
        ("1e3", Err(AccountingError::InvalidNumber)),
        ("0", Err(AccountingError::NonPositive)),
        ("-1", Err(AccountingError::InvalidNumber)),
    ] {
        assert_eq!(yen(text), expected);
    }
}
