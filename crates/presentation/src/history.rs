//! 台帳の履歴の画面（記録の詳細・履歴の一覧）。
//!
//! アプリ層の台帳（[`LedgerEvent`]）を受けて JSON を作るだけで、時計も保存先も使わない。
use crate::discord::{
    button, danger_button, embed_message, primary_button, select_menu, select_option, shortened,
    COLOR_ACCOUNTING, COLOR_DANGER,
};
use crate::error::{Problem, UiResult};
use crate::record::{
    amount_text, grouped_number, paged_embed_message, reason_line, receipt_label, seconds,
    summary_details, validate_message,
};
use roomshare_application::error::{invalid_data, AppError, StorageError};
use roomshare_application::ids::SessionId;
use roomshare_application::ledger::LedgerEvent as Event;
use roomshare_application::record::Preview;
use roomshare_domain::ledger::RecordFamily;
use serde_json::Value;

fn invalid() -> Problem {
    Problem::App(invalid_data())
}

pub fn event_label(e: &Event) -> &'static str {
    use roomshare_domain::ledger::{EntryKind, RecordStep};
    match e.kind() {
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
pub fn expense_detail_events(events: &[Event], id: &str) -> UiResult<Value> {
    expense_detail_events_page(events, id, 0)
}
pub fn expense_detail_events_page(events: &[Event], id: &str, page: usize) -> UiResult<Value> {
    let related: Vec<_> = events
        .iter()
        .filter(|e| e.receipt().is_some_and(|r| r.record().as_str() == id))
        .collect();
    let head = related.last().ok_or(Problem::App(AppError::Storage(
        StorageError::ReceiptReadFailed,
    )))?;
    let r = head.receipt().ok_or_else(invalid)?;
    let history = related
        .iter()
        .map(|e| {
            let r = e.receipt().ok_or_else(invalid)?;
            Ok(ja!(
                "change.event_line",
                actor = crate::record::actor(e.actor()),
                at = seconds(e.recorded_at()),
                kind = event_label(e),
                reason = r.change().map(reason_line).unwrap_or_default()
            ))
        })
        .collect::<UiResult<Vec<_>>>()?
        .join("\n");
    let adjustment = r.family() == RecordFamily::Adjustment;
    let mut body = summary_details(&r.preview)?;
    let cancelled = head.kind().is_cancelled();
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
    if related.len() > 1 || r.change().is_some() {
        body.push_str(&ja!("change.related", events = history));
    }
    body.push_str(&ja!(
        "record.detail_footer",
        actor = crate::record::actor(head.actor()),
        at = seconds(r.at),
        id = receipt_label(r)
    ));
    let mut rows = vec![];
    if !cancelled {
        rows.push(vec![
            primary_button(ja!("change.correct"), &format!("v1:r:change:{id}:correct")),
            danger_button(ja!("change.cancel"), &format!("v1:r:change:{id}:cancel")),
        ]);
    }
    rows.push(vec![
        button(ja!("adjustment.open"), &format!("v1:r:adjust:{id}")),
        button(ja!("menu.back_to_account"), "v1:n:account"),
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
        rows,
        &format!("v1:e:detail:{id}:text"),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn accounting_history(events: &[Event], page: usize) -> UiResult<Value> {
    accounting_history_with_skips(events, &[], page)
}
pub fn accounting_history_with_skips(
    events: &[Event],
    skips: &[roomshare_application::billing::BillingSkip],
    page: usize,
) -> UiResult<Value> {
    enum Item<'a> {
        Event(&'a Event),
        Skip(&'a roomshare_application::billing::BillingSkip),
    }
    let mut sorted = events
        .iter()
        .map(Item::Event)
        .chain(skips.iter().map(Item::Skip))
        .collect::<Vec<_>>();
    sorted.sort_by_key(|e| {
        std::cmp::Reverse(match e {
            Item::Event(e) => (e.recorded_at(), e.seq().get(), 0, 0),
            Item::Skip(s) => (s.at, s.after.map(|seq| seq.get()).unwrap_or(0), 1, s.order),
        })
    });
    let total_pages = sorted.len().div_ceil(10);
    let page = page.min(total_pages.saturating_sub(1));
    let mut lines = vec![];
    let mut options = vec![];
    for (index, item) in sorted.iter().skip(page * 10).take(10).enumerate() {
        let e = match item {
            Item::Event(e) => e,
            Item::Skip(s) => {
                let period = crate::billing::occurrence_period(s.occurrence)?;
                lines.push(ja!(
                    "billing.skip_history",
                    at = seconds(s.at),
                    period = period,
                    title = s.title
                ));
                options.push(select_option(
                    &ja!("history.skip_option", period = period, title = s.title),
                    &format!(
                        "v1:b:occurrence:{}:{}:{}",
                        s.occurrence.rule.get(),
                        s.occurrence.month,
                        index + 1
                    ),
                    ja!("billing.no_charge"),
                ));
                continue;
            }
        };
        if let Some(r) = e.settled() {
            lines.push(ja!("settlement.history", at = seconds(r.at)));
            options.push(select_option(
                ja!("settlement.history_option"),
                &format!("v1:s:result:{}:0", r.confirmation.as_str()),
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
                at = seconds(e.recorded_at()),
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
            &format!("v1:e:detail:{}:{}", r.record().as_str(), e.seq().get()),
            if r.family() == RecordFamily::Adjustment && kind.is_empty() {
                ja!("adjustment.open")
            } else {
                kind
            },
        ));
    }
    let title = if sorted.is_empty() {
        lines.push(ja!("change.history_empty").into());
        ja!("history.empty_title").into()
    } else {
        ja!("change.history_title", count = total_pages, page = page + 1)
    };
    let mut rows = vec![];
    if !options.is_empty() {
        rows.push(vec![select_menu(
            "v1:e:history:pick",
            ja!("history.placeholder"),
            options,
        )]);
    }
    let mut navigation = vec![];
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &format!("v1:e:history:{}", page - 1),
        ));
    }
    if page + 1 < total_pages {
        navigation.push(button(
            ja!("change.next"),
            &format!("v1:e:history:{}", page + 1),
        ));
    }
    navigation.push(button(ja!("menu.back_to_account"), "v1:n:account"));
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
        "v1:b:list:pick" => {
            return matches!(parts.as_slice(), ["v1", "b", "detail", rule] if valid_rule(rule))
                .then(|| route.to_string());
        }
        "v1:b:detail:pick" => {
            let valid = match parts.as_slice() {
                ["v1", "b", "occurrence", rule, month] => valid_occurrence(rule, month),
                ["v1", "e", "detail", record] => crate::record::route::segment(record),
                _ => false,
            };
            return valid.then(|| route.to_string());
        }
        "v1:b:occurrences:pick" => {
            return matches!(parts.as_slice(), ["v1", "b", "occurrence", rule, month] if valid_occurrence(rule, month))
                .then(|| route.to_string());
        }
        _ => {}
    }
    let task_selection = match (data["custom_id"].as_str()?, parts.as_slice()) {
        ("v1:t:list:pick", ["v1", "t", "detail", task, "0"]) => {
            task.strip_prefix("T-").and_then(SessionId::parse).is_some()
        }
        ("v1:t:history:pick", ["v1", "t", "from", seq]) => seq
            .parse::<u64>()
            .is_ok_and(|n| n > 0 && n.to_string() == *seq),
        ("v1:e:history:pick", _) => false,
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
                .parse::<u8>()
                .is_ok_and(|n| (1..=10).contains(&n) && n.to_string() == *index)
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
