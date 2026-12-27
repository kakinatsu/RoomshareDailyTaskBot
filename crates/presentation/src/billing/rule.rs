//! 定期支払いの設定の一覧と詳細。
use super::checked;
use super::occurrence::state_text;
use super::route::{BillingRoute, DETAIL_PICK, LIST_PICK};
use super::schedule::{occurrence_period, plan, schedule_summary};
use super::terms::terms_details;
use crate::amount::grouped_number;
use crate::delivery::delivery_text;
use crate::discord::route::MenuRoute;
use crate::discord::{
    button, danger_button, embed_message, paged_embed_message, primary_button, select_menu,
    select_option, shortened, text_parts, COLOR_ACCOUNTING, COLOR_MUTED,
};
use crate::error::{Problem, UiResult};
use crate::record::route::{BrowseRoute, RecordDetailView};
use roomshare_application::billing::*;
use roomshare_domain::billing::*;
use serde_json::{json, Value};

/// ページ送りで本文が分かれても、表示中のページ末尾に照合用IDを残す。
pub(super) fn with_rule_id(mut v: Value, no: BillingRuleNo) -> UiResult<Value> {
    if let Some(embeds) = v["embeds"].as_array_mut() {
        if let Some(last) = embeds.last_mut() {
            let text = format!(
                "{}\n-# ID: {no}",
                last["description"].as_str().unwrap_or("")
            );
            let color = last["color"].clone();
            let mut parts = text_parts(&text, 4096).into_iter();
            last["description"] = json!(parts.next().unwrap_or_default());
            embeds.extend(parts.map(|part| json!({"description":part,"color":color})));
        }
    }
    checked(v)
}

pub(super) fn paged_title(title: &str, total: usize, size: usize, page: usize) -> String {
    if total == 0 {
        title.into()
    } else {
        ja!(
            "billing.paged_title",
            count = total.div_ceil(size),
            page = page + 1,
            title = title
        )
    }
}

pub fn list(rules: &[(BillingRule, Option<ScheduledOccurrence>)], page: usize) -> UiResult<Value> {
    let page = page.min(rules.len().saturating_sub(1) / 10);
    let mut lines = vec![];
    let mut options = vec![];
    for (rule, next) in rules.iter().skip(page * 10).take(10) {
        let form = rule.terms.form();
        let item_title = form.title.replace(['\r', '\n'], " ");
        let title = if rule.ending.is_some() {
            ja!("billing.ended_title", title = item_title)
        } else {
            item_title.clone()
        };
        let label = if rule.ending.is_some() {
            let suffix_units = ja!("billing.ended_title", title = "")
                .encode_utf16()
                .count();
            ja!(
                "billing.ended_title",
                title = shortened(&item_title, 100_usize.saturating_sub(suffix_units))
            )
        } else {
            item_title
        };
        let amount = match rule.terms.kind() {
            BillingKind::Fixed => ja!(
                "billing.fixed_amount",
                amount = grouped_number(&form.amount)
            ),
            BillingKind::Variable => ja!("billing.variable_amount").into(),
        };
        let next_text = match next {
            Some(p) => plan(*p)?,
            None => ja!("billing.no_next").into(),
        };
        lines.push(ja!(
            "billing.list_item",
            amount = amount,
            next = next_text,
            title = title
        ));
        let description = match rule.terms.kind() {
            BillingKind::Fixed => ja!("billing.fixed_option", amount = amount),
            BillingKind::Variable => ja!(
                "billing.variable_option",
                interval = rule.terms.schedule().interval.get()
            ),
        };
        options.push(option(
            &label,
            &BillingRoute::Detail(rule.no, None).custom_id(),
            &description,
        ));
    }
    if rules.is_empty() {
        lines.push(ja!("billing.empty").into());
    }
    let mut navigation = vec![];
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &BillingRoute::List(page - 1).custom_id(),
        ));
    }
    if (page + 1) * 10 < rules.len() {
        navigation.push(button(
            ja!("change.next"),
            &BillingRoute::List(page + 1).custom_id(),
        ));
    }
    navigation.push(button(
        ja!("menu.back_to_account"),
        &MenuRoute::Account.custom_id(),
    ));
    let selection = if options.is_empty() {
        vec![]
    } else {
        vec![select_menu(
            LIST_PICK,
            ja!("billing.list_placeholder"),
            options,
        )]
    };
    checked(embed_message(
        &paged_title(ja!("billing.list_title"), rules.len(), 10, page),
        &lines.join("\n"),
        COLOR_ACCOUNTING,
        vec![
            selection,
            vec![primary_button(
                ja!("billing.new"),
                &BillingRoute::New.custom_id(),
            )],
            navigation,
        ],
    ))
}

pub fn detail(
    rule: &BillingRule,
    next: Option<ScheduledOccurrence>,
    recent: &[(
        BillingMonth,
        roomshare_application::record::Receipt,
        OccurrenceState,
    )],
    waiting: &[(BillingMonth, OccurrenceState)],
    delivery: roomshare_application::record::Delivery,
    page: usize,
) -> UiResult<Value> {
    let title = if rule.ending.is_some() {
        ja!("billing.ended_title", title = rule.terms.form().title)
    } else {
        rule.terms.form().title
    };
    let mut sections = vec![match rule.terms.kind() {
        BillingKind::Fixed => format!(
            "{}\n{}",
            ja!(
                "billing.fixed_amount_line",
                amount = grouped_number(&rule.terms.form().amount)
            ),
            terms_details(&rule.terms)?
        ),
        BillingKind::Variable => terms_details(&rule.terms)?,
    }];
    let next_text = match next {
        Some(p) => plan(p)?,
        None => ja!("billing.no_next").into(),
    };
    sections.push(format!(
        "{}\n{}",
        schedule_summary(&rule.terms)?,
        ja!("billing.next_line", next = next_text)
    ));
    let mut history_lines = vec![];
    let mut options = vec![];
    let mut selected = std::collections::BTreeSet::new();
    for (month, state) in waiting
        .iter()
        .rev()
        .filter(|(_, s)| *s == OccurrenceState::Pending)
        .take(5)
    {
        let o = rule
            .occurrence(*month)
            .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
        let period = occurrence_period(o)?;
        let value = BillingRoute::Occurrence(rule.no, *month, None).custom_id();
        if selected.insert(value.clone()) {
            history_lines.push(ja!(
                "billing.occurrence_item",
                period = period,
                state = state_text(*state)
            ));
            options.push(option(
                &ja!("billing.waiting_option", period = period),
                &value,
                ja!("billing.waiting_description"),
            ));
        }
    }
    for (month, receipt, state) in recent.iter().rev().take(10) {
        let o = rule
            .occurrence(*month)
            .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
        let period = occurrence_period(o)?;
        let amount = match &receipt.preview {
            roomshare_application::record::Preview::Expense { expense, .. } => {
                grouped_number(&expense.terms().amount().as_integer().to_string())
            }
            roomshare_application::record::Preview::Adjustment { .. } => String::new(),
        };
        let value = BrowseRoute::detail(receipt.record(), RecordDetailView::Top).custom_id();
        if selected.insert(value.clone()) {
            history_lines.push(ja!(
                "billing.recent",
                amount = amount,
                period = period,
                state = state_text(*state)
            ));
            options.push(option(
                &ja!("billing.recent_option", amount = amount, period = period),
                &value,
                state_text(*state),
            ));
        }
    }
    if !history_lines.is_empty() {
        sections.push(history_lines.join("\n"));
    }
    let selection = if options.is_empty() {
        vec![]
    } else {
        vec![select_menu(
            DETAIL_PICK,
            ja!("billing.detail_placeholder"),
            options,
        )]
    };
    let primary = if rule.terms.kind() == BillingKind::Variable {
        vec![primary_button(
            ja!("billing.occurrences"),
            &BillingRoute::Occurrences(rule.no, 0).custom_id(),
        )]
    } else {
        vec![]
    };
    let mut status_lines = vec![];
    let destructive = if let Some(last) = rule.ending {
        status_lines.push(ja!("billing.ending", month = last));
        vec![]
    } else {
        vec![danger_button(
            ja!("billing.end"),
            &BillingRoute::End(rule.no).custom_id(),
        )]
    };
    status_lines.push(delivery_text(delivery).into());
    sections.push(status_lines.join("\n"));
    with_rule_id(
        paged_embed_message(
            &title,
            &sections.join("\n\n"),
            if rule.ending.is_some() {
                COLOR_MUTED
            } else {
                COLOR_ACCOUNTING
            },
            None,
            vec![
                selection,
                primary,
                destructive,
                vec![button(
                    ja!("billing.back"),
                    &BillingRoute::List(0).custom_id(),
                )],
            ],
            |page| BillingRoute::Detail(rule.no, Some(page)).custom_id(),
            page,
        ),
        rule.no,
    )
}

pub(super) fn option(label: &str, value: &str, description: &str) -> Value {
    // 選択肢内ではDiscordのメンション・日時構文を展開できない。
    select_option(
        &label.replace('<', "＜").replace('>', "＞"),
        value,
        &description.replace('<', "＜").replace('>', "＞"),
    )
}
