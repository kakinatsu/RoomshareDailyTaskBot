//! 立替・残高調整の内容の要約。
use super::record_label;
use crate::amount::{emphasized, grouped_number, yen};
use crate::billing::format_jst_date;
use crate::discord::seconds;
use crate::error::UiResult;
use crate::member_display::label as member_label;
use roomshare_application::record::{
    AdjustmentDraft, Member, Person, Preview, Receipt, Reference, ReferenceTarget, Share,
};
use roomshare_domain::expense::{ExpenseDate, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordFamily, RecordStep};
use roomshare_domain::time::Timestamp;
use roomshare_domain::MemberId;

pub(super) fn split_label(split: Option<SplitMethod>) -> &'static str {
    match split {
        Some(SplitMethod::Share(ShareSplit::Ratio)) => ja!("expense.split.ratio"),
        Some(SplitMethod::Amounts) => ja!("expense.split.amounts"),
        Some(SplitMethod::Share(ShareSplit::Equal)) | None => ja!("expense.split.equal"),
    }
}

pub(super) fn preview_name(p: &Preview, id: &MemberId, name: &str) -> String {
    crate::member_display::name(
        id,
        name,
        p.people().into_iter().map(|p| (p.id(), p.name().as_str())),
    )
}

pub(super) fn ratio_suffix(form: &roomshare_domain::expense::Expense, id: &MemberId) -> String {
    if form.terms().allocation().method() != SplitMethod::Share(ShareSplit::Ratio) {
        return String::new();
    }
    match form
        .terms()
        .allocation()
        .ratio_weights()
        .and_then(|weights| weights.get(id))
    {
        Some(weight) => ja!(
            "expense.summary.weight",
            weight = weight.decimal_or_fraction()
        ),
        None => ja!("expense.summary.not_participating").into(),
    }
}

pub(super) fn expense_person(
    p: &Preview,
    form: &roomshare_domain::expense::Expense,
    line: &Share,
) -> String {
    ja!(
        "expense.summary.person",
        delta = emphasized(&grouped_number(&yen(&line.delta, true))),
        name = preview_name(p, line.person.id(), line.person.name().as_str()),
        share = grouped_number(&yen(&line.share, false)),
        weight = ratio_suffix(form, line.person.id())
    )
}

/// 「2026/12/28」。
pub(crate) fn short_date(on: ExpenseDate) -> String {
    let date = on.jst_date();
    format!("{:04}/{:02}/{:02}", date.year, date.month, date.day)
}

/// 「2026/12/28（月）」。
pub(crate) fn long_date(on: ExpenseDate) -> String {
    format_jst_date(on.jst_date())
}

/// 確認に示す立替日の行。`now` より後の日なら、注意を添える。
pub(super) fn date_line(p: &Preview, now: Timestamp) -> String {
    let Some(on) = p.expense_date().or_else(|| ExpenseDate::day_of(now)) else {
        return String::new();
    };
    let mut line = ja!("expense.date_line", date = long_date(on));
    if on.is_after_day_of(now) {
        line.push_str(ja!("expense.date_future"));
    }
    line
}

/// 記録に添える日付。立替の登録なら立替日、ほかはそれをした日時。`style` は Discord の時刻の書式。
pub(crate) fn record_date(r: &Receipt, style: char) -> String {
    let on = match r.step() {
        RecordStep::Registered => expense_date(r),
        RecordStep::Corrected | RecordStep::Cancelled => None,
    };
    on.map_or_else(|| format!("<t:{}:{style}>", seconds(r.at)), short_date)
}

/// 受領の立替日。
pub(crate) fn expense_date(r: &Receipt) -> Option<ExpenseDate> {
    match r.family() {
        RecordFamily::Expense => r
            .preview
            .expense_date()
            .or_else(|| ExpenseDate::day_of(r.at)),
        RecordFamily::Adjustment => None,
    }
}

pub fn summary(p: &Preview) -> UiResult<String> {
    let details = summary_details(p)?;
    Ok(match p {
        Preview::Expense { expense, .. } => ja!(
            "expense.summary.body",
            amount = grouped_number(&expense.terms().amount().as_integer().to_string()),
            details = details,
            title = expense.title()
        ),
        Preview::Adjustment { .. } => details,
    })
}

pub(crate) fn summary_details(p: &Preview) -> UiResult<String> {
    let (form, payer, lines) = match p {
        Preview::Adjustment {
            adjustment,
            reference,
            ..
        } => {
            let draft = AdjustmentDraft {
                form: adjustment.to_form(),
                reference: reference.clone(),
            };
            let members = p
                .people()
                .into_iter()
                .map(Person::as_member)
                .collect::<Vec<_>>();
            p.adjustment_lines()?;
            return Ok(adjustment_summary(&draft, &members));
        }
        Preview::Expense { expense, payer, .. } => (expense, payer, p.expense_lines()?),
    };
    let mut t = ja!(
        "expense.summary.details",
        payer_name = preview_name(p, form.terms().payer(), payer.as_str())
    );
    t.push('\n');
    for line in lines {
        t.push('\n');
        t.push_str(&expense_person(p, form, &line));
    }
    if !form.description().is_empty() {
        t.push_str(&ja!(
            "expense.description",
            description = form.description()
        ));
    }
    Ok(t)
}

/// 残高調整の参照先の表示（E-n・A-n・S-n）。
fn reference_label(r: &Reference) -> String {
    match &r.target {
        ReferenceTarget::Record(family, no) => record_label(*family, *no),
        ReferenceTarget::Settlement(id) => id.as_str().into(),
    }
}

pub(super) fn adjustment_summary(a: &AdjustmentDraft, members: &[Member]) -> String {
    let shown = members
        .iter()
        .filter(|m| m.id().as_str() == a.form.increase || m.id().as_str() == a.form.decrease)
        .cloned()
        .collect::<Vec<_>>();
    let person = |id: &str| {
        shown
            .iter()
            .find(|m| m.id().as_str() == id)
            .map(|m| member_label(m, &shown, 100))
            .unwrap_or_else(|| id.into())
    };
    let reference = a.reference.as_ref().map(reference_label);
    ja!(
        "adjustment.summary",
        amount = grouped_number(
            &roomshare_domain::PositiveYen::parse_input(&a.form.amount)
                .map(|a| a.as_integer().to_string())
                .unwrap_or_else(|_| a.form.amount.clone())
        ),
        decrease = person(&a.form.decrease),
        increase = person(&a.form.increase),
        reason = a.form.reason,
        reference = reference
            .as_deref()
            .unwrap_or(ja!("adjustment.no_reference"))
    )
}
