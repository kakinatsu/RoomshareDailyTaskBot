//! 台帳の履歴の画面（記録の詳細・履歴の一覧）。
//!
//! アプリ層の台帳（[`LedgerEvent`]）を受けて JSON を作るだけで、時計も保存先も使わない。
use crate::amount::grouped_number;
use crate::billing::route::{
    history_row_value, DETAIL_PICK, LIST_PICK as BILLING_LIST_PICK, OCCURRENCES_PICK,
};
use crate::discord::route::MenuRoute;
use crate::discord::validation::validate_message;
use crate::discord::{
    actor, button, danger_button, embed_message, paged_embed_message, primary_button, seconds,
    select_menu, select_option, shortened, COLOR_ACCOUNTING, COLOR_DANGER,
};
use crate::error::{Problem, UiResult};
use crate::record::route::{prepare_id, BrowseRoute, RecordDetailView, HISTORY_PICK};
use crate::record::{
    amount_text, expense_date, long_date, reason_line, receipt_label, record_date, summary_details,
};
use crate::settlement::route::SettlementRoute;
use crate::task::route::{HISTORY_PICK as TASK_HISTORY_PICK, LIST_PICK as TASK_LIST_PICK};
use roomshare_application::error::invalid_data;
use roomshare_application::ids::SessionId;
use roomshare_application::ledger::LedgerEvent as Event;
use roomshare_application::record::flow::Entry;
use roomshare_application::record::query::{
    HistoryItem, HistoryPage, RecordDetail, HISTORY_PAGE_SIZE,
};
use roomshare_application::record::Preview;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::{EntryKind, RecordFamily, RecordStep};
use serde_json::Value;

fn invalid() -> Problem {
    Problem::App(invalid_data())
}

pub fn event_label(e: &Event) -> &'static str {
    entry_label(e.kind())
}
fn entry_label(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Record(
            RecordFamily::Expense | RecordFamily::Adjustment,
            RecordStep::Corrected,
        ) => ja!("change.correct"),
        EntryKind::Record(
            RecordFamily::Expense | RecordFamily::Adjustment,
            RecordStep::Cancelled,
        ) => ja!("change.cancel"),
        EntryKind::Record(RecordFamily::Adjustment, RecordStep::Registered) => {
            ja!("adjustment.open")
        }
        // 精算の確定には、この見出しを使わない（呼び出し側が別に扱う）。
        EntryKind::Record(RecordFamily::Expense, RecordStep::Registered)
        | EntryKind::SettlementConfirmed => ja!("expense.registered"),
    }
}
pub fn expense_detail(detail: &RecordDetail, page: usize) -> UiResult<Value> {
    let head = detail.latest();
    let r = &head.receipt;
    let id = r.record();
    let history = detail
        .history()
        .map(|entry| {
            let receipt = &entry.receipt;
            ja!(
                "change.event_line",
                actor = actor(entry.actor),
                date = record_date(receipt, 'f'),
                kind = entry_label(EntryKind::Record(receipt.family(), receipt.step())),
                reason = receipt.change().map(reason_line).unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let adjustment = r.family() == RecordFamily::Adjustment;
    let mut body = summary_details(&r.preview)?;
    let cancelled = r.step() == RecordStep::Cancelled;
    if let Some(occurrence) = r.recurring {
        body.push('\n');
        body.push_str(&crate::billing::occurrence_label(occurrence)?);
    }
    if cancelled {
        body.push_str(if adjustment {
            ja!("adjustment.cancelled")
        } else {
            ja!("change.status_cancelled")
        });
    }
    if detail.has_earlier_entries() || r.change().is_some() {
        body.push_str(&ja!("change.related", events = history));
    }
    body.push_str(&ja!(
        "record.detail_footer",
        actor = actor(head.actor),
        date = expense_date(r).map_or_else(|| format!("<t:{}:f>", seconds(r.at)), long_date),
        id = receipt_label(r)
    ));
    let mut rows = vec![];
    if !cancelled {
        rows.push(vec![
            primary_button(
                ja!("change.correct"),
                &prepare_id(&Entry::Change(id.clone(), ChangeIntent::Correct)),
            ),
            danger_button(
                ja!("change.cancel"),
                &prepare_id(&Entry::Change(id.clone(), ChangeIntent::Cancel)),
            ),
        ]);
    }
    rows.push(vec![
        button(
            ja!("adjustment.open"),
            &prepare_id(&Entry::Adjustment(Some(id.clone()))),
        ),
        button(ja!("menu.back_to_account"), &MenuRoute::Account.custom_id()),
    ]);
    let title = ja!(
        "record.detail_title",
        amount = grouped_number(&amount_text(&r.preview)),
        title = match &r.preview {
            Preview::Expense { expense, .. } => expense.title(),
            Preview::Adjustment { .. } => ja!("adjustment.open"),
        }
    );
    let title = if cancelled {
        ja!("record.cancelled_title", title = title)
    } else {
        title
    };
    let v = paged_embed_message(
        &title,
        &body,
        if cancelled {
            COLOR_DANGER
        } else {
            COLOR_ACCOUNTING
        },
        None,
        rows,
        |page| BrowseRoute::detail(id, RecordDetailView::Text(page)).custom_id(),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn accounting_history(history: &HistoryPage) -> UiResult<Value> {
    let total_pages = history.total_pages();
    let page = history.index();
    let mut lines = vec![];
    let mut options = vec![];
    for (index, item) in history.items().iter().enumerate() {
        let e = match item {
            HistoryItem::Event(e) => e,
            HistoryItem::Skip(s) => {
                let period = crate::billing::occurrence_period(s.occurrence)?;
                lines.push(ja!(
                    "billing.skip_history",
                    at = seconds(s.at),
                    period = period,
                    title = s.title
                ));
                options.push(select_option(
                    &ja!("history.skip_option", period = period, title = s.title),
                    &history_row_value(s.occurrence.rule, s.occurrence.month, index + 1),
                    ja!("billing.no_charge"),
                ));
                continue;
            }
        };
        if let Some(r) = e.settled() {
            lines.push(ja!("settlement.history", at = seconds(r.at)));
            options.push(select_option(
                ja!("settlement.history_option"),
                &SettlementRoute::result(&r.confirmation, 0).custom_id(),
                &crate::settlement::history_description(&r.plan),
            ));
            continue;
        }
        let r = e.receipt().ok_or_else(invalid)?;
        let amount = grouped_number(&amount_text(&r.preview));
        let title = match &r.preview {
            Preview::Adjustment { .. } => ja!("adjustment.open"),
            Preview::Expense { expense, .. } => expense.title(),
        };
        let kind = match (e.kind().is_cancelled(), r.change()) {
            (true, _) => ja!("history.cancel_kind"),
            (false, Some(_)) => ja!("change.correct"),
            (false, None) if r.family() == RecordFamily::Adjustment => "",
            (false, None) => ja!("expense.registered"),
        };
        lines.push(if r.family() == RecordFamily::Adjustment {
            ja!(
                "history.adjustment_item",
                amount = amount,
                at = seconds(e.recorded_at()),
                kind = kind
            )
            .trim_start()
            .to_string()
        } else {
            ja!(
                "change.history_item",
                amount = amount,
                date = record_date(r, 'd'),
                kind = kind,
                title = title
            )
        });
        let option_amount = shortened(&amount, 60);
        let option_title = shortened(title, 98 - option_amount.encode_utf16().count());
        options.push(select_option(
            &ja!(
                "record.detail_title",
                amount = option_amount,
                title = option_title
            ),
            &BrowseRoute::detail(r.record(), RecordDetailView::HistoryRow(e.seq().get()))
                .custom_id(),
            if r.family() == RecordFamily::Adjustment && kind.is_empty() {
                ja!("adjustment.open")
            } else {
                kind
            },
        ));
    }
    let title = if history.items().is_empty() {
        lines.push(ja!("change.history_empty").into());
        ja!("history.empty_title").into()
    } else {
        ja!("change.history_title", count = total_pages, page = page + 1)
    };
    let mut rows = vec![];
    if !options.is_empty() {
        rows.push(vec![select_menu(
            HISTORY_PICK,
            ja!("history.placeholder"),
            options,
        )]);
    }
    let mut navigation = vec![];
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &BrowseRoute::History(page - 1).custom_id(),
        ));
    }
    if page + 1 < total_pages {
        navigation.push(button(
            ja!("change.next"),
            &BrowseRoute::History(page + 1).custom_id(),
        ));
    }
    navigation.push(button(
        ja!("menu.back_to_account"),
        &MenuRoute::Account.custom_id(),
    ));
    rows.push(navigation);
    let v = embed_message(&title, &lines.join("\n"), COLOR_ACCOUNTING, rows);
    validate_message(&v)?;
    Ok(v)
}

pub fn selection(data: &Value) -> Option<String> {
    let values = data["values"].as_array()?;
    if values.len() != 1 {
        return None;
    }
    let route = values.first()?.as_str()?;
    if !route.is_ascii() || route.len() > 100 {
        return None;
    }
    let parts = route.split(':').collect::<Vec<_>>();
    let valid_rule = |rule: &str| {
        rule.parse::<u64>()
            .ok()
            .and_then(roomshare_domain::billing::BillingRuleNo::new)
            .is_some_and(|n| n.get().to_string() == rule)
    };
    let valid_occurrence = |rule: &str, month: &str| {
        valid_rule(rule)
            && roomshare_domain::billing::BillingMonth::parse(month)
                .is_ok_and(|m| m.to_string() == month)
    };
    // メニューごとに閲覧先だけを許す。値を汎用のボタン経路として受け付けない。
    match data["custom_id"].as_str()? {
        BILLING_LIST_PICK => {
            return matches!(parts.as_slice(), ["v1", "b", "detail", rule] if valid_rule(rule))
                .then(|| route.to_string());
        }
        DETAIL_PICK => {
            let valid = match parts.as_slice() {
                ["v1", "b", "occurrence", rule, month] => valid_occurrence(rule, month),
                ["v1", "e", "detail", record] => crate::record::route::segment(record),
                _ => false,
            };
            return valid.then(|| route.to_string());
        }
        OCCURRENCES_PICK => {
            return matches!(parts.as_slice(), ["v1", "b", "occurrence", rule, month] if valid_occurrence(rule, month))
                .then(|| route.to_string());
        }
        _ => {}
    }
    let task_selection = match (data["custom_id"].as_str()?, parts.as_slice()) {
        (TASK_LIST_PICK, ["v1", "t", "detail", task, "0"]) => {
            task.strip_prefix("T-").and_then(SessionId::parse).is_some()
        }
        (TASK_HISTORY_PICK, ["v1", "t", "from", seq]) => seq
            .parse::<u64>()
            .is_ok_and(|n| n > 0 && n.to_string() == *seq),
        (HISTORY_PICK, _) => false,
        _ => return None,
    };
    if task_selection {
        return Some(route.to_string());
    }
    let valid = match parts.as_slice() {
        ["v1", "e", "detail", record, seq] => {
            crate::record::route::segment(record)
                && seq
                    .parse::<u64>()
                    .is_ok_and(|n| n > 0 && n.to_string() == *seq)
        }
        ["v1", "s", "result", confirmation, "0"] => SessionId::parse(confirmation).is_some(),
        ["v1", "b", "occurrence", rule, month, index] => {
            if !index
                .parse::<usize>()
                .is_ok_and(|n| (1..=HISTORY_PAGE_SIZE).contains(&n) && n.to_string() == *index)
            {
                return None;
            }
            return valid_occurrence(rule, month)
                .then(|| format!("v1:b:occurrence:{rule}:{month}"));
        }
        ["v1", "b", "occurrence", rule, month] => valid_occurrence(rule, month),
        _ => false,
    };
    valid.then(|| route.to_string())
}
