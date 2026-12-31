//! 定期支払いの作成と終了の確認。
use super::route::BillingRoute;
use super::rule::with_rule_id;
use super::schedule::{format_run_date, period};
use super::terms::{kind_label, terms_summary};
use crate::amount::grouped_number;
use crate::discord::route::RouteInput;
use crate::discord::{
    button, danger_button, paged_embed_message, success_button, validation, COLOR_CONFIRM,
    COLOR_DANGER,
};
use crate::error::{Problem, UiResult};
use roomshare_application::billing::flow::DraftEditTarget;
use roomshare_application::billing::*;
use roomshare_domain::billing::*;
use serde_json::Value;

pub fn confirmation(s: &BillingSession, now: roomshare_domain::time::Timestamp) -> UiResult<Value> {
    confirmation_page(s, now, 0)
}

pub fn confirmation_page(
    s: &BillingSession,
    now: roomshare_domain::time::Timestamp,
    page: usize,
) -> UiResult<Value> {
    let terms = s.input.validate(&s.members)?;
    let schedule = terms.schedule();
    let plans = terms
        .plans(3)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let mut sections = vec![terms_summary(&terms)?];
    let mut plan_lines = vec![ja!(
        "billing.plan_header",
        interval = schedule.interval.get(),
        kind = kind_label(terms.kind())
    )];
    for p in plans {
        plan_lines.push(ja!(
            "billing.plan_item",
            date = format_run_date(p.at)?,
            period = period(p.month, p.last_month)
        ));
    }
    sections.push(plan_lines.join("\n"));
    if schedule
        .first_run
        .is_previous_month(now)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?
    {
        sections.extend(overdue_warning(s, &terms, now)?);
    }
    sections.push(ja!("billing.overlap").into());
    let v = paged_embed_message(
        ja!("billing.confirm_title"),
        &sections.join("\n\n"),
        COLOR_CONFIRM,
        None,
        vec![
            vec![success_button(
                ja!("billing.create"),
                &BillingRoute::Create(RouteInput::Valid(s.id.clone())).custom_id(),
            )],
            vec![
                button(
                    ja!("billing.edit_schedule"),
                    &BillingRoute::Edit(s.id.clone(), DraftEditTarget::Schedule).custom_id(),
                ),
                button(
                    ja!("expense.edit"),
                    &BillingRoute::Edit(s.id.clone(), DraftEditTarget::People).custom_id(),
                ),
            ],
            vec![danger_button(
                ja!("draft.discard"),
                &BillingRoute::Discard(RouteInput::Valid(s.id.clone())).custom_id(),
            )],
        ],
        |page| BillingRoute::PreviewPage(s.id.clone(), page).custom_id(),
        page,
    );
    validation::validate_message(&v)?;
    Ok(v)
}

/// 作成するとすぐ処理する回の、件数と対象月。
fn overdue_warning(
    s: &BillingSession,
    terms: &BillingTerms,
    now: roomshare_domain::time::Timestamp,
) -> UiResult<Option<String>> {
    let overdue = s
        .input
        .overdue(now)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let (Some(first), Some(last)) = (overdue.first(), overdue.last()) else {
        return Ok(None);
    };
    let label = |o: &ScheduledOccurrence| period(o.month, o.last_month);
    let count = overdue.len();
    let action = match terms {
        BillingTerms::Fixed(t) => ja!(
            "billing.overdue_fixed",
            count = count,
            total = grouped_number(&t.total(count).to_string())
        ),
        BillingTerms::Variable(_) => ja!("billing.overdue_variable").to_owned(),
    };
    let months = if first == last {
        label(first)
    } else {
        ja!(
            "billing.overdue_range",
            first = label(first),
            last = label(last)
        )
    };
    Ok(Some(ja!(
        "billing.overdue_warning",
        action = action,
        count = count,
        months = months
    )))
}

pub fn end_confirmation(
    s: &BillingSession,
    after: &[BillingMonth],
    page: usize,
) -> UiResult<Value> {
    let BillingStage::EndConfirm(rule, last) = s.stage else {
        return Err(Problem::Ui(ja!("confirmation.mismatch")));
    };
    with_rule_id(
        paged_embed_message(
            ja!("billing.end_title"),
            &ja!(
                "billing.end_confirmation",
                count = after.len(),
                last = last,
                months = if after.is_empty() {
                    String::new()
                } else {
                    ja!(
                        "billing.after_months",
                        months = after
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("、")
                    )
                }
            ),
            COLOR_DANGER,
            None,
            vec![
                vec![danger_button(
                    ja!("billing.confirm_end"),
                    &BillingRoute::EndConfirm(RouteInput::Valid(s.id.clone())).custom_id(),
                )],
                vec![button(
                    ja!("billing.back"),
                    &BillingRoute::Detail(rule, None).custom_id(),
                )],
            ],
            |page| BillingRoute::EndPage(s.id.clone(), page).custom_id(),
            page,
        ),
        rule,
    )
}
