use super::*;
use crate::expense::ShareSplit;

fn m(n: u64) -> MemberId {
    MemberId::parse(&format!("M-{n}")).unwrap()
}

fn members() -> Vec<MemberId> {
    (1..=3).map(m).collect()
}

fn form() -> ExpenseForm {
    ExpenseForm {
        title: "牛乳".into(),
        amount: "1000".into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into(), "M-3".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    }
}

fn terms_err(e: TermsError) -> Result<Expense, ExpenseInputError> {
    Err(ExpenseInputError::Terms(e))
}

#[test]
fn 変動型は設定額を持たないため検証用の1円で均等と比率の人と配分を確かめる() {
    for (split, expected) in [
        (SplitMethod::Share(ShareSplit::Equal), Ok(ShareSplit::Equal)),
        (SplitMethod::Share(ShareSplit::Ratio), Ok(ShareSplit::Ratio)),
    ] {
        let mut input = form();
        input.amount.clear();
        input.split = Some(split);
        input.ratios = [
            ("M-1".into(), "1".into()),
            ("M-2".into(), "2".into()),
            ("M-3".into(), "3".into()),
        ]
        .into();
        assert_eq!(input.validate_recurring(&members()), expected);
    }
}

#[test]
fn 変動型でも件名と人と比率の不正は拒み個別金額と未選択は区別する() {
    for (input, expected) in [
        (
            ExpenseForm {
                title: String::new(),
                ..form()
            },
            Err(ExpenseInputError::Title),
        ),
        (
            ExpenseForm {
                payer: "M-4".into(),
                ..form()
            },
            Err(ExpenseInputError::CandidatesChanged),
        ),
        (
            ExpenseForm {
                participants: vec!["M-1".into(), "M-1".into()],
                ..form()
            },
            Err(TermsError::Participants.into()),
        ),
        (
            ExpenseForm {
                split: Some(SplitMethod::Share(ShareSplit::Ratio)),
                ..form()
            },
            Err(TermsError::Ratios.into()),
        ),
        (
            ExpenseForm {
                split: Some(SplitMethod::Amounts),
                ..form()
            },
            Err(crate::billing::VariableSplitError::Amounts.into()),
        ),
        (
            ExpenseForm {
                split: None,
                ..form()
            },
            Err(TermsError::Split.into()),
        ),
    ] {
        assert_eq!(input.validate_recurring(&members()), expected);
    }
}

fn amount(n: i64, d: i64) -> ExactAmount {
    ExactAmount::new(n.into(), d.into()).unwrap()
}

fn lines(f: &ExpenseForm) -> Vec<(MemberId, ExactAmount, ExactAmount)> {
    f.validate(&members())
        .unwrap()
        .lines()
        .into_iter()
        .map(|l| (l.member().clone(), l.share().clone(), l.delta().clone()))
        .collect()
}

#[test]
fn 均等に分けると負担額は有理数で正確になる() {
    assert_eq!(
        lines(&form()),
        vec![
            (m(1), amount(1000, 3), amount(2000, 3)),
            (m(2), amount(1000, 3), amount(-1000, 3)),
            (m(3), amount(1000, 3), amount(-1000, 3)),
        ]
    );
}

#[test]
fn 負担しない支払者も負担0で並び_ほかの人は含めない() {
    let mut f = form();
    f.participants = vec!["M-2".into()];
    assert_eq!(
        lines(&f),
        vec![
            (m(1), ExactAmount::zero(), amount(1000, 1)),
            (m(2), amount(1000, 1), amount(-1000, 1)),
        ]
    );
}

#[test]
fn 並びは候補の順() {
    let mut f = form();
    f.payer = "M-3".into();
    f.participants = vec!["M-2".into(), "M-1".into()];
    let order: Vec<_> = lines(&f).into_iter().map(|l| l.0).collect();
    assert_eq!(order, members());
}

#[test]
fn 比率と金額で分ける() {
    let mut f = form();
    f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    f.ratios = [("M-1", "0.5"), ("M-2", "1"), ("M-3", "1.5")]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
    assert_eq!(lines(&f)[0].1, amount(500, 3));
    f.ratios.insert("M-1".into(), "0".into());
    assert_eq!(f.validate(&members()), terms_err(TermsError::Ratios));
    f.ratios.remove("M-1");
    assert_eq!(f.validate(&members()), terms_err(TermsError::Ratios));

    let mut f = form();
    f.split = Some(SplitMethod::Amounts);
    f.amounts = [("M-1", "0"), ("M-2", "200"), ("M-3", "800")]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
    assert_eq!(lines(&f)[0].1, ExactAmount::zero());
    f.amounts.insert("M-3".into(), "799".into());
    assert_eq!(f.validate(&members()), terms_err(TermsError::Mismatch));
    f.amounts.insert("M-3".into(), "x".into());
    assert_eq!(f.validate(&members()), terms_err(TermsError::Amounts));
}

#[test]
fn 金額で分けるときの残りは_決めた額の合計を総額から引いたもの() {
    let rest = |amount: &str, amounts: &[(&str, &str)]| {
        let mut f = form();
        f.split = Some(SplitMethod::Amounts);
        f.amount = amount.into();
        f.participants = vec!["M-1".into(), "M-2".into()];
        f.amounts = amounts
            .iter()
            .map(|(id, value)| (id.to_string(), value.to_string()))
            .collect();
        f.amounts_rest().map(|left| {
            let blank = left.blank.iter().map(|m| m.as_str().to_string());
            (
                left.rest.as_rational().to_string(),
                blank.collect::<Vec<_>>(),
            )
        })
    };
    let left = |rest: &str, blank: &[&str]| {
        Some((
            rest.to_string(),
            blank.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
        ))
    };
    assert_eq!(rest("4380", &[]), left("4380", &["M-1", "M-2"]));
    assert_eq!(
        rest("4380", &[("M-1", "3000"), ("M-2", "")]),
        left("1380", &["M-2"])
    );
    assert_eq!(
        rest("4380", &[("M-1", "3000"), ("M-2", "1500")]),
        left("-120", &[])
    );
    assert_eq!(rest("4380", &[("M-1", "三千")]), None);
    assert_eq!(rest("", &[("M-1", "3000")]), None);
    assert_eq!(form().amounts_rest(), None, "均等には残りがない");
}

#[test]
fn 合計金額は100桁まで() {
    let mut f = form();
    f.amount = "9".repeat(100);
    assert!(f.validate(&members()).is_ok());
    f.amount.push('9');
    assert_eq!(f.validate(&members()), terms_err(TermsError::Total));
    f.amount = "0".into();
    assert_eq!(f.validate(&members()), terms_err(TermsError::Total));
}

#[test]
fn 件名と説明の上限は文字数で数える() {
    let mut f = form();
    f.title = "😀".repeat(TITLE_MAX_CHARS);
    assert!(f.validate(&members()).is_ok());
    f.title.push('a');
    assert_eq!(f.validate(&members()), Err(ExpenseInputError::Title));
    f.title = " 　".into();
    assert_eq!(f.validate(&members()), Err(ExpenseInputError::Title));
    let mut f = form();
    f.description = "a".repeat(DESCRIPTION_MAX_CHARS);
    assert!(f.validate(&members()).is_ok());
    f.description.push('a');
    assert_eq!(f.validate(&members()), Err(ExpenseInputError::Description));
}

#[test]
fn 候補にいない人は拒む() {
    let mut f = form();
    f.payer = "M-9".into();
    assert_eq!(
        f.validate(&members()),
        Err(ExpenseInputError::CandidatesChanged)
    );
    let mut f = form();
    f.participants.push("M-9".into());
    assert_eq!(
        f.validate(&members()),
        Err(ExpenseInputError::CandidatesChanged)
    );
}

#[test]
fn 分け方と人の選び方の誤り() {
    let mut f = form();
    f.split = None;
    assert_eq!(f.validate(&members()), terms_err(TermsError::Split));
    let mut f = form();
    f.participants.clear();
    assert_eq!(f.validate(&members()), terms_err(TermsError::Participants));
    let mut f = form();
    f.participants = vec!["M-1".into(), "M-1".into()];
    assert_eq!(f.validate(&members()), terms_err(TermsError::Participants));
}

#[test]
fn 誤りは説明_件名_候補_分け方_合計の順に一つだけ返す() {
    let all_bad = ExpenseForm {
        title: String::new(),
        description: "a".repeat(DESCRIPTION_MAX_CHARS + 1),
        amount: "0".into(),
        payer: "M-9".into(),
        participants: vec![],
        split: None,
        ..ExpenseForm::default()
    };
    assert_eq!(
        all_bad.validate(&members()),
        Err(ExpenseInputError::Description)
    );
    let f = ExpenseForm {
        description: String::new(),
        ..all_bad
    };
    assert_eq!(f.validate(&members()), Err(ExpenseInputError::Title));
    let f = ExpenseForm {
        title: "t".into(),
        ..f
    };
    assert_eq!(
        f.validate(&members()),
        Err(ExpenseInputError::CandidatesChanged)
    );
    let f = ExpenseForm {
        payer: "M-1".into(),
        ..f
    };
    assert_eq!(f.validate(&members()), terms_err(TermsError::Split));
    let f = ExpenseForm {
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..f
    };
    assert_eq!(f.validate(&members()), terms_err(TermsError::Participants));
    let f = ExpenseForm {
        participants: vec!["M-2".into()],
        ..f
    };
    assert_eq!(f.validate(&members()), terms_err(TermsError::Total));
}

#[test]
fn 条件だけなら候補を確かめない() {
    let mut f = form();
    f.payer = "M-9".into();
    assert!(f.terms().is_ok());
}

#[test]
fn 訂正の内容が同じかを比べる() {
    let before = form();
    assert_eq!(form().is_unchanged_from(&before), Ok(true));
    let mut f = form();
    f.description = "メモ".into();
    assert_eq!(f.is_unchanged_from(&before), Ok(false));
    // 比率 1:1:1 は均等と同じ負担でも、分け方が違うので変更あり。
    let mut f = form();
    f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    f.ratios = [("M-1", "1"), ("M-2", "1"), ("M-3", "1")]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
    assert_eq!(f.is_unchanged_from(&before), Ok(false));
    let mut f = form();
    f.amount = "x".into();
    assert_eq!(f.is_unchanged_from(&before), Err(TermsError::Total));
}

#[test]
fn 立替日だけの訂正は変更とみなし_負担額は変えない() {
    let members = members();
    let before = form().validate(&members).unwrap();
    let mut f = form();
    f.expense_date = "2026-12-28".into();
    let after = f.validate(&members).unwrap();
    assert_eq!(f.is_unchanged_from(&form()), Ok(false));
    assert_eq!(before.matches_form(&f), Ok(false));
    assert_eq!(after.matches_form(&f), Ok(true));
    assert_eq!(after.to_form().expense_date, "2026-12-28");
    assert_eq!(after.lines(), before.lines());
}

#[test]
fn 立替日が日付として読めなければ拒む() {
    for text in ["昨日", "2026-02-30", "12/28"] {
        let mut f = form();
        f.expense_date = text.into();
        assert_eq!(
            f.validate(&members()),
            Err(ExpenseInputError::ExpenseDate),
            "{text}"
        );
    }
}

fn rows(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn delta_sum(f: &ExpenseForm) -> ExactAmount {
    lines(f)
        .iter()
        .fold(ExactAmount::zero(), |sum, l| sum.plus(&l.2))
}

#[test]
fn 増減を全員分足すと0になる() {
    let mut f = form();
    assert!(delta_sum(&f).is_zero());
    f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    f.ratios = rows(&[("M-1", "1"), ("M-2", "2"), ("M-3", "4")]);
    assert!(delta_sum(&f).is_zero());
    f.payer = "M-2".into();
    f.participants = vec!["M-1".into(), "M-3".into()];
    assert!(delta_sum(&f).is_zero());
}

#[test]
fn 比率や金額でも負担しない支払者は負担0で並ぶ() {
    let mut f = form();
    f.payer = "M-3".into();
    f.participants = vec!["M-1".into(), "M-2".into()];
    f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    f.ratios = rows(&[("M-1", "1"), ("M-2", "3")]);
    assert_eq!(
        lines(&f),
        vec![
            (m(1), amount(250, 1), amount(-250, 1)),
            (m(2), amount(750, 1), amount(-750, 1)),
            (m(3), ExactAmount::zero(), amount(1000, 1)),
        ]
    );
    f.split = Some(SplitMethod::Amounts);
    f.amounts = rows(&[("M-1", "400"), ("M-2", "600")]);
    assert_eq!(
        lines(&f),
        vec![
            (m(1), amount(400, 1), amount(-400, 1)),
            (m(2), amount(600, 1), amount(-600, 1)),
            (m(3), ExactAmount::zero(), amount(1000, 1)),
        ]
    );
}

#[test]
fn 形の誤った人のidは候補の確認のあとで拒む() {
    // 候補に同じ文字列がなければ、先に「候補にいない」になる。
    let mut f = form();
    f.participants = vec!["x".into()];
    assert_eq!(
        f.validate(&members()),
        Err(ExpenseInputError::CandidatesChanged)
    );
    // 条件だけを読むときは、負担する人の ID の形を最初に見る。
    f.split = None;
    assert_eq!(f.terms(), Err(TermsError::Malformed));
    // 支払った人の ID の形は、合計金額のあとに見る。
    let mut f = form();
    f.payer = "x".into();
    f.amount = "0".into();
    assert_eq!(f.terms(), Err(TermsError::Total));
    f.amount = "1000".into();
    assert_eq!(f.terms(), Err(TermsError::Malformed));
}

#[test]
fn 条件の誤りは比率_人の選び方_合計_支払者_一致の順() {
    let mut f = form();
    f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    f.participants = vec!["M-1".into(), "M-1".into()];
    f.ratios = rows(&[("M-1", "x")]);
    f.amount = "0".into();
    assert_eq!(f.terms(), Err(TermsError::Ratios));
    f.ratios = rows(&[("M-1", "1")]);
    assert_eq!(f.terms(), Err(TermsError::Participants));
    f.participants = vec!["M-1".into()];
    assert_eq!(f.terms(), Err(TermsError::Total));

    let mut f = form();
    f.split = Some(SplitMethod::Amounts);
    f.participants = vec!["M-1".into()];
    f.amounts = rows(&[("M-1", "1")]);
    f.payer = "x".into();
    assert_eq!(f.terms(), Err(TermsError::Malformed));
    f.payer = "M-1".into();
    assert_eq!(f.terms(), Err(TermsError::Mismatch));
}

#[test]
fn 訂正の比べ方の細部() {
    let before = form();
    // 件名だけ変えても変更あり。
    let mut f = form();
    f.title = "パン".into();
    assert_eq!(f.is_unchanged_from(&before), Ok(false));
    // 比率は読んだあとの値で比べる。
    let mut before = form();
    before.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    before.ratios = rows(&[("M-1", "1"), ("M-2", "1"), ("M-3", "2")]);
    let mut f = before.clone();
    f.ratios = rows(&[("M-1", "1.0"), ("M-2", "1"), ("M-3", "2.00")]);
    assert_eq!(f.is_unchanged_from(&before), Ok(true));
    // 両方が読めなければ、この入力の誤りを先に返す。
    let mut f = form();
    f.split = None;
    let mut broken_before = form();
    broken_before.amount = "x".into();
    assert_eq!(f.is_unchanged_from(&broken_before), Err(TermsError::Split));
    assert_eq!(
        form().is_unchanged_from(&broken_before),
        Err(TermsError::Total)
    );
}
