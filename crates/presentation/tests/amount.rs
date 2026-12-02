#![allow(
    clippy::unwrap_used,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]

use num_rational::BigRational;
use roomshare_domain::ExactAmount;
use roomshare_presentation::amount::{emphasized, grouped_number, mixed, yen};

#[test]
fn 分子と分母の全数字を上付き下付きにし分数スラッシュでつなぐ() {
    let value = BigRational::new(1_234_567_890_u64.into(), 12_345_678_901_u64.into());
    assert_eq!(mixed(&value, false), "¹²³⁴⁵⁶⁷⁸⁹⁰\u{2044}₁₂₃₄₅₆₇₈₉₀₁円");
}

#[test]
fn 整数と帯分数と一円未満を丸めず符号付きでも表す() {
    for (numerator, denominator, unsigned, signed) in [
        (0, 1, "0円", "＋0円"),
        (600, 1, "600円", "＋600円"),
        (-600, 1, "−600円", "−600円"),
        (1201, 2, "600¹⁄₂円", "＋600¹⁄₂円"),
        (-1201, 2, "−600¹⁄₂円", "−600¹⁄₂円"),
        (3001, 3, "1000¹⁄₃円", "＋1000¹⁄₃円"),
        (1000, 7, "142⁶⁄₇円", "＋142⁶⁄₇円"),
        (1, 2, "¹⁄₂円", "＋¹⁄₂円"),
        (-1, 2, "−¹⁄₂円", "−¹⁄₂円"),
    ] {
        let value = BigRational::new(numerator.into(), denominator.into());
        assert_eq!(mixed(&value, false), unsigned);
        assert_eq!(mixed(&value, true), signed);
        let exact = ExactAmount::new(numerator.into(), denominator.into()).unwrap();
        assert_eq!(yen(&exact, false), unsigned);
        assert_eq!(yen(&exact, true), signed);
    }
}

#[test]
fn 桁区切りは整数部だけで分子分母には入れない() {
    let value = BigRational::new(1_003_001_001_u64.into(), 1003.into());
    assert_eq!(
        grouped_number(&mixed(&value, false)),
        "1,000,000¹⁰⁰¹⁄₁₀₀₃円"
    );
    assert_eq!(grouped_number("−12345¹⁄₂円"), "−12,345¹⁄₂円");
    assert_eq!(grouped_number("＋¹⁰⁰¹⁄₁₀₀₃円"), "＋¹⁰⁰¹⁄₁₀₀₃円");
    let hundred_digits = "1".repeat(100);
    let value = BigRational::new(hundred_digits.parse().unwrap(), 1.into())
        + BigRational::new(1001.into(), 1003.into());
    assert_eq!(
        grouped_number(&mixed(&value, true)),
        format!("＋1{}¹⁰⁰¹⁄₁₀₀₃円", ",111".repeat(33))
    );
}

#[test]
fn 端数の強調は符号と整数部に限り整数なら円まで太字にする() {
    for (formatted, expected) in [
        ("600円", "**600円**"),
        ("＋600円", "**＋600円**"),
        ("−1,200円", "**−1,200円**"),
        ("0円", "**0円**"),
        ("＋0円", "**＋0円**"),
        ("600¹⁄₂円", "**600**¹⁄₂円"),
        ("＋600¹⁄₂円", "**＋600**¹⁄₂円"),
        ("−12,345¹⁄₂円", "**−12,345**¹⁄₂円"),
        ("＋¹⁄₂円", "**＋**¹⁄₂円"),
        ("−¹⁄₂円", "**−**¹⁄₂円"),
        ("¹⁄₂円", "¹⁄₂円"),
    ] {
        assert_eq!(emphasized(formatted), expected);
        assert!(!emphasized(formatted).contains("****"));
    }
}
