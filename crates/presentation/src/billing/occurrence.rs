//! 請求回の一覧と詳細、請求なし。
use super::rule::{option, paged_title, with_rule_id};
use super::schedule::{format_jst_datetime, occurrence_period, plan};
use crate::discord::{
    button, danger_button, embed_message, paged_embed_message, primary_button, select_menu,
    COLOR_ACCOUNTING, COLOR_CONFIRM, COLOR_DANGER, COLOR_MUTED, COLOR_SUCCESS,
};
use crate::error::{Problem, UiResult};
use roomshare_application::billing::flow::OccurrenceBlock;
use roomshare_application::billing::*;
use roomshare_domain::billing::*;
use serde_json::Value;

pub fn occurrence_buttons(
    o: BillingOccurrence,
    allow_registration: bool,
    detail: bool,
) -> Vec<Value> {
    let mut buttons = vec![];
    if allow_registration {
        buttons.push(primary_button(
            ja!("billing.register_amount"),
            &format!("v1:b:register:{}:{}", o.rule.get(), o.month),
        ));
    }
    buttons.push(button(
        ja!("billing.skip"),
        &format!(
            "v1:b:{}:{}:{}",
            if detail { "skipdetail" } else { "skip" },
            o.rule.get(),
            o.month
        ),
    ));
    buttons
}

pub fn skip_confirmation(
    rule: &BillingRule,
    o: BillingOccurrence,
    id: &str,
    detail: bool,
) -> UiResult<Value> {
    let at = rule
        .terms
        .schedule()
        .occurrence(o.month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?
        .at;
    with_rule_id(
        embed_message(
            ja!("billing.skip_title"),
            &ja!(
                "billing.skip_confirmation",
                datetime = format_jst_datetime(at)?,
                period = occurrence_period(o)?,
                title = rule.terms.form().title
            ),
            COLOR_CONFIRM,
            vec![
                vec![danger_button(
                    ja!("billing.confirm_skip"),
                    &format!("v1:b:skipconfirm:{id}"),
                )],
                vec![button(
                    if detail {
                        ja!("billing.back_occurrence")
                    } else {
                        ja!("billing.quit")
                    },
                    &if detail {
                        format!("v1:b:occurrence:{}:{}", o.rule.get(), o.month)
                    } else {
                        "v1:b:quit".into()
                    },
                )],
            ],
        ),
        rule.no,
    )
}

pub fn state_text(state: OccurrenceState) -> &'static str {
    match state {
        OccurrenceState::Pending => ja!("billing.pending"),
        OccurrenceState::Registered => ja!("expense.registered"),
        OccurrenceState::NoCharge => ja!("billing.no_charge"),
        OccurrenceState::Cancelled => ja!("billing.cancelled"),
    }
}

pub fn occurrences(
    no: BillingRuleNo,
    title: &str,
    rows: &[(BillingOccurrence, OccurrenceState)],
    total: usize,
    page: usize,
) -> UiResult<Value> {
    let page = page.min(total.saturating_sub(1) / 5);
    let mut lines = vec![];
    let mut options = vec![];
    for (o, state) in rows {
        let period = occurrence_period(*o)?;
        lines.push(ja!(
            "billing.occurrence_item",
            period = period,
            state = state_text(*state)
        ));
        options.push(option(
            &period,
            &format!("v1:b:occurrence:{}:{}", no.get(), o.month),
            state_text(*state),
        ));
    }
    if total == 0 {
        lines.push(ja!("billing.occurrences_empty").into());
    }
    let mut navigation = vec![];
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &format!("v1:b:occurrences:{}:{}", no.get(), page - 1),
        ));
    }
    if (page + 1) * 5 < total {
        navigation.push(button(
            ja!("change.next"),
            &format!("v1:b:occurrences:{}:{}", no.get(), page + 1),
        ));
    }
    navigation.push(button(
        ja!("billing.back"),
        &format!("v1:b:detail:{}", no.get()),
    ));
    let selection = if options.is_empty() {
        vec![]
    } else {
        vec![select_menu(
            "v1:b:occurrences:pick",
            ja!("billing.occurrences_placeholder"),
            options,
        )]
    };
    with_rule_id(
        embed_message(
            &paged_title(
                &ja!("billing.occurrences_title", title = title),
                total,
                5,
                page,
            ),
            &lines.join("\n"),
            COLOR_ACCOUNTING,
            vec![selection, navigation],
        ),
        no,
    )
}

pub fn occurrence_detail(
    rule: &BillingRule,
    o: BillingOccurrence,
    state: OccurrenceState,
    key: Option<&str>,
    page: usize,
) -> UiResult<Value> {
    let scheduled = rule
        .terms
        .schedule()
        .occurrence(o.month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let mut lines = vec![plan(scheduled)?, state_text(state).into()];
    let mut primary = vec![];
    if state == OccurrenceState::Pending && rule.ending.is_none_or(|last| o.month <= last) {
        primary.push(primary_button(
            ja!("billing.register_amount"),
            &format!("v1:b:register:{}:{}", o.rule.get(), o.month),
        ));
    }
    if let Some(key) = key {
        primary.push(button(ja!("expense.detail"), &format!("v1:e:detail:{key}")));
    }
    let skip = if state.allows_skip() {
        vec![danger_button(
            ja!("billing.skip"),
            &format!("v1:b:skipdetail:{}:{}", o.rule.get(), o.month),
        )]
    } else {
        vec![]
    };
    if let Some(last) = rule.ending {
        if o.month > last {
            lines.push(ja!(
                "billing.ended_request",
                month = ja!("billing.month", month = last.month(), year = last.year())
            ));
        }
    }
    let color = match state {
        OccurrenceState::Pending => COLOR_ACCOUNTING,
        OccurrenceState::Registered => COLOR_SUCCESS,
        OccurrenceState::NoCharge => COLOR_MUTED,
        OccurrenceState::Cancelled => COLOR_DANGER,
    };
    with_rule_id(
        paged_embed_message(
            &ja!(
                "billing.occurrence_title",
                period = occurrence_period(o)?,
                title = rule.terms.form().title
            ),
            &lines.join("\n"),
            color,
            None,
            vec![
                primary,
                skip,
                vec![button(
                    ja!("billing.back"),
                    &format!("v1:b:detail:{}", o.rule.get()),
                )],
            ],
            |page| format!("v1:b:occurrencetext:{}:{}:{page}", o.rule.get(), o.month),
            page,
        ),
        rule.no,
    )
}

pub fn blocked(block: &OccurrenceBlock) -> UiResult<Value> {
    Ok(match block {
        OccurrenceBlock::AlreadyRegistered { record } => embed_message(
            ja!("message.error_title"),
            ja!("billing.already_registered"),
            COLOR_CONFIRM,
            vec![
                vec![button(
                    ja!("expense.detail"),
                    &format!("v1:e:detail:{}", record.as_str()),
                )],
                vec![danger_button(
                    ja!("change.cancel"),
                    &format!("v1:r:change:{}:cancel", record.as_str()),
                )],
            ],
        ),
        OccurrenceBlock::Cancelled { occurrence } => embed_message(
            ja!("message.error_title"),
            ja!("billing.cancelled"),
            COLOR_DANGER,
            vec![occurrence_buttons(*occurrence, false, false)],
        ),
        OccurrenceBlock::NoCharge { rule } => embed_message(
            ja!("message.error_title"),
            ja!("billing.no_charge"),
            COLOR_CONFIRM,
            vec![vec![button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", rule.get()),
            )]],
        ),
        OccurrenceBlock::Ended { occurrence, last } => {
            let month = ja!("billing.month", month = last.month(), year = last.year());
            embed_message(
                ja!("message.error_title"),
                &ja!("billing.ended_request", month = month),
                COLOR_CONFIRM,
                vec![occurrence_buttons(*occurrence, false, false)],
            )
        }
    })
}
