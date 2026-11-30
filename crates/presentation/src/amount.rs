//! 金額の表示。正確な有理数を「1¹⁄₃円」「＋666²⁄₃円」の形にし、整数の部分を3桁ごとに区切る。
//! 表示は値を丸めない。

use num_rational::BigRational;
use num_traits::{Signed, Zero};
use roomshare_domain::ExactAmount;

const SUPERSCRIPT: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
const SUBSCRIPT: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];

/// 正確な額を「整数＋上付き分子⁄下付き分母＋円」の形にする。`signed` なら 0 以上に「＋」を付ける。
pub fn mixed(value: &BigRational, signed: bool) -> String {
    let sign = if value.is_negative() {
        ja!("amount.negative_sign")
    } else if signed {
        ja!("amount.positive_sign")
    } else {
        ""
    };
    let v = value.abs();
    let whole = v.to_integer();
    // 0 以上なので、小数部の分子は「分子 ÷ 分母」の余り。分母は約分したまま変わらない。
    let fraction = v.fract();
    let rem = fraction.numer();
    let number = if rem.is_zero() {
        whole.to_string()
    } else {
        let numerator: String = rem
            .to_string()
            .bytes()
            .map(|digit| SUPERSCRIPT[usize::from(digit - b'0')])
            .collect();
        let denominator: String = v
            .denom()
            .to_string()
            .bytes()
            .map(|digit| SUBSCRIPT[usize::from(digit - b'0')])
            .collect();
        let integer = if whole.is_zero() {
            String::new()
        } else {
            whole.to_string()
        };
        format!("{integer}{numerator}⁄{denominator}")
    };
    ja!("amount.yen", number = number, sign = sign)
}

/// [`mixed`] の、業務層の額を受け取る形。
pub fn yen(value: &ExactAmount, signed: bool) -> String {
    mixed(value.as_rational(), signed)
}

/// 整数部の ASCII 数字だけを3桁ごとに区切る。上付きの分子・下付きの分母は区切らない。
pub fn grouped_number(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            out.push(c);
            continue;
        }
        let mut digits = vec![c];
        while let Some(d) = chars.next_if(char::is_ascii_digit) {
            digits.push(d);
        }
        let count = digits.len();
        for (index, digit) in digits.into_iter().enumerate() {
            if index > 0 && (count - index) % 3 == 0 {
                out.push(',');
            }
            out.push(digit);
        }
    }
    out
}

/// 端数があれば符号と整数部だけを太字にし、整数だけなら「円」まで太字にする。
/// 符号のない1円未満の額では、空の太字を作らない。
pub fn emphasized(formatted: &str) -> String {
    if formatted.contains('⁄') {
        let fraction_start = formatted.find(|c| SUPERSCRIPT.contains(&c)).unwrap_or(0);
        let (integer, fraction) = formatted.split_at(fraction_start);
        if integer.is_empty() {
            formatted.into()
        } else {
            format!("**{integer}**{fraction}")
        }
    } else {
        format!("**{formatted}**")
    }
}
