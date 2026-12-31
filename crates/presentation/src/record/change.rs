//! 訂正・取消の前後の差の文章。
use super::summary::{date_line, long_date, preview_name, ratio_suffix, summary};
use super::{amount_text, expense_of};
use crate::amount::{grouped_number, yen};
use crate::error::UiResult;
use roomshare_application::record::{change_delta, Change, Preview};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordFamily;
use roomshare_domain::time::Timestamp;
use roomshare_domain::MemberId;
use std::collections::BTreeSet;

pub fn change_kind(ch: &Change) -> &'static str {
    match ch.intent {
        ChangeIntent::Cancel => ja!("change.cancel"),
        ChangeIntent::Correct => ja!("change.correct"),
    }
}

pub fn reason_line(ch: &Change) -> String {
    if ch.reason.text.is_empty() {
        String::new()
    } else {
        ja!("change.reason_line", reason = ch.reason.text)
    }
}

/// `id` の人の名前。訂正後の内容を先に、なければ訂正前の内容から引く。
fn change_name(before: &Preview, after: &Preview, id: &MemberId) -> String {
    let people = before
        .people()
        .into_iter()
        .chain(after.people())
        .map(|p| p.id())
        .collect::<BTreeSet<_>>();
    let name_of = |id: &MemberId| {
        after
            .name_of(id)
            .or_else(|| before.name_of(id))
            .unwrap_or("")
    };
    crate::member_display::name(
        id,
        after
            .name_of(id)
            .or_else(|| before.name_of(id))
            .unwrap_or(id.as_str()),
        people.into_iter().map(|id| (id, name_of(id))),
    )
}

pub(super) fn delta_summary(ch: &Change, after: &Preview, changed_only: bool) -> String {
    change_delta(&ch.before, after, ch.intent)
        .iter()
        .filter(|(_, v)| !changed_only || !v.is_zero())
        .map(|(id, v)| {
            ja!(
                "change.delta_line",
                delta = grouped_number(&yen(v, true)),
                name = change_name(&ch.before, after, id)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn change_conditions(ch: &Change, after: &Preview, now: Timestamp) -> UiResult<String> {
    let conditions = |p: &Preview| -> UiResult<String> {
        let mut body = condition_summary(p)?;
        // 定期支払いは対象月で見分けるので、立替日を並べない。
        if ch.family() == RecordFamily::Expense && ch.recurring.is_none() {
            body.push_str(&date_line(p, now));
        }
        Ok(body)
    };
    let body = ja!(
        "change.confirmation.body",
        after = match ch.intent {
            ChangeIntent::Cancel => match ch.family() {
                RecordFamily::Adjustment => ja!("adjustment.cancelled").into(),
                RecordFamily::Expense => ja!("change.cancel_after").into(),
            },
            ChangeIntent::Correct => conditions(after)?,
        },
        before = conditions(&ch.before)?,
        delta = delta_summary(ch, after, false)
    );
    Ok(body)
}

pub(super) fn with_settled_notice(ch: &Change, body: String) -> String {
    if ch.settled {
        format!("{}\n{}", ja!("settlement.closed_notice"), body)
    } else {
        body
    }
}

pub(super) fn change_confirmation_body(
    ch: &Change,
    after: &Preview,
    now: Timestamp,
) -> UiResult<String> {
    let reason = if ch.reason.text.is_empty() {
        String::new()
    } else {
        ja!("change.confirmation.reason", reason = ch.reason.text)
    };
    Ok(with_settled_notice(
        ch,
        format!("{reason}{}", change_conditions(ch, after, now)?),
    ))
}

pub(super) fn total(p: &Preview) -> UiResult<String> {
    Ok(ja!(
        "amount.yen",
        number = grouped_number(&amount_text(p)),
        sign = ""
    ))
}

pub(super) fn change_person(ch: &Change, after: &Preview, p: &Preview) -> UiResult<String> {
    let (form, _) = expense_of(p)?;
    Ok(change_name(&ch.before, after, form.terms().payer()))
}

fn allocation_label(p: &Preview, detailed: bool) -> String {
    let expense = match p {
        Preview::Expense { expense, .. } => expense,
        Preview::Adjustment { .. } => return ja!("expense.split.equal").into(),
    };
    let allocation = expense.terms().allocation();
    match allocation.method() {
        SplitMethod::Share(ShareSplit::Ratio) if detailed => ja!(
            "change.ratio",
            values = p
                .people()
                .into_iter()
                .filter_map(|person| allocation
                    .ratio_weights()
                    .and_then(|weights| weights.get(person.id())))
                .map(|weight| weight.decimal_or_fraction())
                .collect::<Vec<_>>()
                .join(":")
        ),
        SplitMethod::Share(ShareSplit::Ratio) => ja!("expense.split.ratio").into(),
        SplitMethod::Amounts => ja!("expense.split.amounts").into(),
        SplitMethod::Share(ShareSplit::Equal) => ja!("expense.split.equal").into(),
    }
}

pub(super) fn changed_shares(ch: &Change, after: &Preview) -> String {
    let ids = ch
        .before
        .people()
        .into_iter()
        .chain(after.people())
        .map(|p| p.id())
        .collect::<BTreeSet<_>>();
    let mut lines = vec![];
    for id in ids {
        let old = ch.before.share_of(id);
        let new = after.share_of(id);
        if old != new {
            lines.push(ja!(
                "change.share_line",
                after = grouped_number(&yen(&new, false)),
                before = grouped_number(&yen(&old, false)),
                name = change_name(&ch.before, after, id)
            ));
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        ja!("change.shares_section", people = lines.join("\n"))
    }
}

pub(super) fn changed_fields(ch: &Change, after: &Preview, detailed: bool) -> UiResult<String> {
    let old = &ch.before;
    let (old_form, _) = expense_of(old)?;
    let (new_form, _) = expense_of(after)?;
    let mut lines = vec![];
    if old_form.title() != new_form.title() {
        lines.push(ja!(
            "change.field",
            after = new_form.title(),
            before = old_form.title(),
            label = ja!("expense.field.title")
        ));
    }
    let old_total = total(old)?;
    let new_total = total(after)?;
    if old_total != new_total {
        lines.push(ja!(
            "change.field",
            after = new_total,
            before = old_total,
            label = ja!("change.amount")
        ));
    }
    if old_form.terms().payer() != new_form.terms().payer() {
        lines.push(ja!(
            "change.field",
            after = change_person(ch, after, after)?,
            before = change_person(ch, after, old)?,
            label = ja!("expense.field.payer")
        ));
    }
    if old_form.terms().allocation() != new_form.terms().allocation() {
        let old_label = allocation_label(old, true);
        let new_label = allocation_label(after, true);
        if old_label != new_label {
            lines.push(if detailed {
                ja!(
                    "change.field",
                    after = new_label,
                    before = old_label,
                    label = ja!("expense.field.split")
                )
            } else {
                ja!("change.split_changed").into()
            });
        }
    }
    if let (Some(before), Some(after)) = (old_form.expense_date(), new_form.expense_date()) {
        if before != after {
            lines.push(ja!(
                "change.field",
                after = long_date(after),
                before = long_date(before),
                label = ja!("expense.date")
            ));
        }
    }
    if old_form.description() != new_form.description() {
        lines.push(ja!("change.description_changed").into());
    }
    Ok(lines.join("\n"))
}

fn condition_summary(p: &Preview) -> UiResult<String> {
    let (form, payer, lines) = match p {
        Preview::Adjustment { .. } => return summary(p),
        Preview::Expense { expense, payer, .. } => (expense, payer, p.expense_lines()?),
    };
    let mut body = ja!(
        "change.conditions",
        amount = total(p)?,
        payer_name = preview_name(p, form.terms().payer(), payer.as_str()),
        title = form.title()
    );
    if !form.description().is_empty() {
        body.push_str(&ja!(
            "expense.description",
            description = form.description()
        ));
    }
    let people = lines
        .iter()
        .map(|l| {
            ja!(
                "change.burden_line",
                amount = grouped_number(&yen(&l.share, false)),
                name = preview_name(p, l.person.id(), l.person.name().as_str()),
                weight = ratio_suffix(form, l.person.id())
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    body.push_str(&ja!("change.shares_section", people = people));
    Ok(body)
}
