//! 精算の画面。アプリ層の手順の結果（[`SettlementScreen`]）を受けて JSON を作るだけで、時計も保存先も使わない。
use crate::amount::{grouped_number, mixed};
use crate::discord::route::{MenuRoute, RouteResult};
use crate::discord::validation::validate_message;
use crate::discord::{
    button, danger_button, embed_message, message, message_rows, paged_embed_message,
    primary_button, seconds, success_button, COLOR_ACCOUNTING, COLOR_CONFIRM, COLOR_SUCCESS,
};
use crate::error::{Problem, UiResult};
use crate::history::event_label;
use crate::record::record_date;
use crate::record::route::{prepare_id, BrowseRoute};
use roomshare_application::error::{AppError, StorageError};
use roomshare_application::ids::SessionId;
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::flow::Entry;
use roomshare_application::record::Delivery;
use roomshare_application::settlement::flow::{PlanView, SettlementScreen};
use roomshare_application::settlement::{Plan, Settlement};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::{BookId, ExactAmount, MemberId};
use route::{SettlementRoute, SettlementViewAction};
use serde_json::Value;
use std::collections::BTreeSet;

pub fn screen(book: &BookId, screen: &SettlementScreen) -> UiResult<Value> {
    match screen {
        SettlementScreen::Preview { plan, id, page } => preview(plan, id, *page),
        SettlementScreen::Targets {
            plan,
            events,
            id,
            page,
        } => targets(book, plan, events, id, *page),
        SettlementScreen::Result {
            settlement,
            events,
            post,
            page,
        } => result(book, settlement, events, *post, *page),
        SettlementScreen::Discarded => Ok(message(
            ja!("settlement.discarded"),
            vec![button(
                ja!("menu.back_to_account"),
                &MenuRoute::Account.custom_id(),
            )],
        )),
    }
}

fn person(p: &Plan, id: &MemberId) -> String {
    p.members
        .iter()
        .find(|m| m.id() == id)
        .map(|m| {
            crate::member_display::name(
                m.id(),
                m.name().as_str(),
                p.members.iter().map(|m| (m.id(), m.name().as_str())),
            )
        })
        .unwrap_or_else(|| id.as_str().into())
}
fn balances(p: &Plan, rows: &[(MemberId, ExactAmount)]) -> UiResult<String> {
    p.members
        .iter()
        .map(|m| {
            let value = rows
                .iter()
                .find(|(id, _)| id == m.id())
                .map(|(_, a)| mixed(a.as_rational(), true))
                .unwrap_or_else(|| mixed(&Default::default(), true));
            Ok(ja!(
                "settlement.balance_line",
                person = person(p, m.id()),
                value = grouped_number(&value)
            ))
        })
        .collect::<UiResult<Vec<_>>>()
        .map(|v| v.join("\n"))
}
fn transfers(p: &Plan) -> String {
    if p.transfers.is_empty() {
        return ja!("settlement.no_transfers").into();
    }
    p.transfers
        .iter()
        .map(|t| {
            ja!(
                "settlement.transfer",
                amount = grouped_number(&t.amount().as_integer().to_string()),
                receiver = person(p, t.receiver()),
                sender = person(p, t.sender())
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
pub(crate) fn history_description(p: &Plan) -> String {
    if p.transfers.is_empty() {
        return ja!("settlement.history_no_transfers").into();
    }
    p.transfers
        .iter()
        .map(|t| {
            ja!(
                "settlement.history_transfer",
                amount = grouped_number(&t.amount().as_integer().to_string()),
                receiver = person(p, t.receiver()),
                sender = person(p, t.sender())
            )
        })
        .collect::<Vec<_>>()
        .join("／")
}
fn summary(p: &Plan) -> UiResult<String> {
    Ok(ja!(
        "settlement.summary",
        before = balances(p, &p.before)?,
        transfers = transfers(p)
    ))
}
fn carry_section(p: &Plan) -> UiResult<String> {
    if p.carry.iter().all(|(_, amount)| amount.is_zero()) {
        Ok(String::new())
    } else {
        Ok(ja!(
            "settlement.carry_section",
            carry = balances(p, &p.carry)?
        ))
    }
}

fn view_id(id: &SessionId, view: PlanView, page: usize) -> String {
    SettlementRoute::View(id.clone(), SettlementViewAction::Known(view), page).custom_id()
}

pub fn preview(p: &Plan, id: &SessionId, page: usize) -> UiResult<Value> {
    if p.targets.is_empty() {
        return Ok(message_rows(
            &ja!("settlement.carry_only", carry = carry_section(p)?),
            vec![
                vec![primary_button(
                    ja!("settlement.recalculate"),
                    &SettlementRoute::New.custom_id(),
                )],
                vec![button(
                    ja!("menu.back_to_account"),
                    &MenuRoute::Account.custom_id(),
                )],
            ],
        ));
    }
    let previous = p
        .previous_at
        .map(|at| format!("<t:{}:f>", seconds(at)))
        .unwrap_or_else(|| ja!("settlement.first").into());
    let latest = p
        .latest_expense_at
        .map(|at| format!("<t:{}:f>", seconds(at)))
        .unwrap_or_else(|| ja!("settlement.no_expense").into());
    let body = ja!(
        "settlement.preview",
        count = p.targets.len(),
        latest = latest,
        previous = previous,
        summary = summary(p)?
    );
    let v = paged_embed_message(
        ja!("settlement.preview_title"),
        &body,
        COLOR_CONFIRM,
        Some(success_button(
            ja!("settlement.confirm"),
            &SettlementRoute::confirm(id).custom_id(),
        )),
        vec![
            vec![
                button(
                    ja!("settlement.targets"),
                    &view_id(id, PlanView::Targets, 0),
                ),
                button(
                    ja!("settlement.recalculate"),
                    &SettlementRoute::Recalculate(id.clone()).custom_id(),
                ),
            ],
            vec![danger_button(
                ja!("settlement.discard"),
                &SettlementRoute::Discard(id.clone()).custom_id(),
            )],
        ],
        |page| view_id(id, PlanView::Preview, page),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
fn target_lines(
    book: &BookId,
    p: &Plan,
    events: &[LedgerEvent],
    full_balances: bool,
) -> UiResult<String> {
    let restored = p
        .targets
        .iter()
        .map(|seq| {
            let e = events
                .iter()
                .find(|e| e.seq() == *seq)
                .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
            let r = e
                .receipt()
                .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
            Ok((e, r, e.restore(book)?.delta))
        })
        .collect::<UiResult<Vec<_>>>()?;
    let mut display = p.clone();
    if !full_balances && p.carry.iter().all(|(_, a)| a.is_zero()) {
        let people = restored
            .iter()
            .flat_map(|(_, _, delta)| delta.iter().map(|(id, _)| id))
            .collect::<BTreeSet<_>>();
        display.members.retain(|m| people.contains(m.id()));
    }
    restored
        .into_iter()
        .map(|(e, r, delta)| {
            let deltas = delta
                .into_iter()
                .map(|(id, a)| {
                    ja!(
                        "settlement.balance_line",
                        person = person(&display, &id),
                        value = grouped_number(&mixed(a.as_rational(), true))
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(ja!(
                "settlement.target_line",
                date = record_date(r, 'f'),
                delta = deltas,
                kind = event_label(e),
                title = match &r.preview {
                    roomshare_application::record::Preview::Expense { expense, .. } =>
                        expense.title(),
                    roomshare_application::record::Preview::Adjustment { adjustment, .. } =>
                        adjustment.reason(),
                }
            ))
        })
        .collect::<UiResult<Vec<_>>>()
        .map(|v| v.join("\n\n"))
}
pub fn targets(
    book: &BookId,
    p: &Plan,
    events: &[LedgerEvent],
    id: &SessionId,
    page: usize,
) -> UiResult<Value> {
    let body = ja!(
        "settlement.target_body",
        carry = carry_section(p)?,
        targets = target_lines(book, p, events, false)?
    );
    let v = paged_embed_message(
        ja!("settlement.target_title"),
        &body,
        COLOR_ACCOUNTING,
        None,
        vec![vec![button(
            ja!("settlement.back_to_plan"),
            &view_id(id, PlanView::Preview, 0),
        )]],
        |page| view_id(id, PlanView::Targets, page),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn result(
    book: &BookId,
    r: &Settlement,
    events: &[LedgerEvent],
    post: Delivery,
    page: usize,
) -> UiResult<Value> {
    let body = ja!(
        "settlement.result",
        actor = format!("<@{}>", r.actor),
        at = seconds(r.at),
        carry = carry_section(&r.plan)?,
        delivery = delivery_label(post),
        id = r.id.as_str(),
        summary = summary(&r.plan)?,
        targets = target_lines(book, &r.plan, events, true)?
    );
    let record = RecordKey::parse(r.confirmation.as_str())
        .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
    let v = paged_embed_message(
        if post == Delivery::Sent {
            ja!("settlement.result_title")
        } else {
            ja!("settlement.unsent_title")
        },
        &body,
        if post == Delivery::Sent {
            COLOR_SUCCESS
        } else {
            COLOR_CONFIRM
        },
        None,
        vec![
            vec![
                button(
                    ja!("settlement.adjust"),
                    &prepare_id(&Entry::Adjustment(Some(record))),
                ),
                button(
                    ja!("settlement.current_balances"),
                    &BrowseRoute::Balances.custom_id(),
                ),
            ],
            vec![
                button(
                    ja!("settlement.details_history"),
                    &BrowseRoute::History(0).custom_id(),
                ),
                button(ja!("menu.back_to_account"), &MenuRoute::Account.custom_id()),
            ],
        ],
        |page| SettlementRoute::result(&r.confirmation, page).custom_id(),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn delivery_label(status: Delivery) -> &'static str {
    match status {
        Delivery::Sent => ja!("settlement.delivery_sent"),
        Delivery::Pending => ja!("settlement.delivery_pending"),
        Delivery::Sending | Delivery::Failed => ja!("settlement.delivery_unknown"),
    }
}
pub fn public_post(r: &Settlement) -> UiResult<Value> {
    let mut display = r.plan.clone();
    if r.plan.carry.iter().all(|(_, a)| a.is_zero()) {
        display.members.retain(|m| {
            r.plan
                .transfers
                .iter()
                .any(|t| t.sender() == m.id() || t.receiver() == m.id())
        });
    }
    let body = ja!(
        "settlement.public",
        actor = format!("<@{}>", r.actor),
        at = seconds(r.at),
        carry = carry_section(&r.plan)?,
        transfers = transfers(&display)
    );
    let v = embed_message(
        ja!("settlement.result_title"),
        &body,
        COLOR_SUCCESS,
        vec![vec![button(
            ja!("expense.detail"),
            &SettlementRoute::result(&r.confirmation, 0).custom_id(),
        )]],
    );
    validate_message(&v)?;
    Ok(v)
}

pub mod route;

/// 失敗の理由。結果の表示と確定では、同じ案を見直すボタンも出す。
pub fn problem_screen(route: &RouteResult<SettlementRoute>, text: &str) -> Value {
    use crate::discord::COLOR_DANGER;
    let mut buttons = vec![primary_button(
        ja!("settlement.recalculate"),
        &SettlementRoute::New.custom_id(),
    )];
    match route {
        Ok(route @ (SettlementRoute::Result(..) | SettlementRoute::Confirm(_))) => {
            buttons.push(button(ja!("result.recheck"), &route.custom_id()));
        }
        Ok(
            SettlementRoute::New
            | SettlementRoute::Discard(_)
            | SettlementRoute::Recalculate(_)
            | SettlementRoute::View(..),
        )
        | Err(_) => {}
    }
    embed_message(
        ja!("message.error_title"),
        text,
        COLOR_DANGER,
        vec![
            buttons,
            vec![button(
                ja!("menu.back_to_account"),
                &MenuRoute::Account.custom_id(),
            )],
        ],
    )
}
