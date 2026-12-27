//! 精算の画面。アプリ層の手順の結果（[`SettlementScreen`]）を受けて JSON を作るだけで、時計も保存先も使わない。
use crate::amount::{grouped_number, mixed};
use crate::discord::validation::validate_message;
use crate::discord::{
    button, danger_button, embed_message, message, message_rows, paged_embed_message,
    primary_button, success_button, COLOR_ACCOUNTING, COLOR_CONFIRM, COLOR_SUCCESS,
};
use crate::error::{Problem, UiResult};
use crate::history::event_label;
use crate::record::seconds;
use roomshare_application::error::{AppError, StorageError};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::settlement::flow::{PostStatus, SettlementScreen};
use roomshare_application::settlement::{Plan, Settlement};
use roomshare_domain::{BookId, ExactAmount, MemberId};
use serde_json::Value;
use std::collections::BTreeSet;

pub fn screen(book: &BookId, screen: &SettlementScreen) -> UiResult<Value> {
    match screen {
        SettlementScreen::Preview { plan, id, page } => preview(plan, id.as_str(), *page),
        SettlementScreen::Targets {
            plan,
            events,
            id,
            page,
        } => targets(book, plan, events, id.as_str(), *page),
        SettlementScreen::Result {
            settlement,
            events,
            post,
            page,
        } => result(book, settlement, events, *post, *page),
        SettlementScreen::Discarded => Ok(message(
            ja!("settlement.discarded"),
            vec![button(ja!("menu.back_to_account"), "v1:n:account")],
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
pub fn preview(p: &Plan, id: &str, page: usize) -> UiResult<Value> {
    if p.targets.is_empty() {
        return Ok(message_rows(
            &ja!("settlement.carry_only", carry = carry_section(p)?),
            vec![
                vec![primary_button(ja!("settlement.recalculate"), "v1:s:new")],
                vec![button(ja!("menu.back_to_account"), "v1:n:account")],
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
        vec![
            vec![success_button(
                ja!("settlement.confirm"),
                &format!("v1:s:confirm:{id}"),
            )],
            vec![
                button(ja!("settlement.targets"), &format!("v1:s:targets:{id}:0")),
                button(
                    ja!("settlement.recalculate"),
                    &format!("v1:s:recalculate:{id}"),
                ),
            ],
            vec![danger_button(
                ja!("settlement.discard"),
                &format!("v1:s:discard:{id}"),
            )],
        ],
        &format!("v1:s:preview:{id}"),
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
                at = seconds(e.recorded_at()),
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
    id: &str,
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
        vec![vec![button(
            ja!("settlement.back_to_plan"),
            &format!("v1:s:preview:{id}:0"),
        )]],
        &format!("v1:s:targets:{id}"),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn result(
    book: &BookId,
    r: &Settlement,
    events: &[LedgerEvent],
    post: PostStatus,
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
    let v = paged_embed_message(
        if post == PostStatus::Sent {
            ja!("settlement.result_title")
        } else {
            ja!("settlement.unsent_title")
        },
        &body,
        if post == PostStatus::Sent {
            COLOR_SUCCESS
        } else {
            COLOR_CONFIRM
        },
        vec![
            vec![
                button(
                    ja!("settlement.adjust"),
                    &format!("v1:r:adjust:{}", r.confirmation.as_str()),
                ),
                button(ja!("settlement.current_balances"), "v1:e:balances"),
            ],
            vec![
                button(ja!("settlement.details_history"), "v1:e:history:0"),
                button(ja!("menu.back_to_account"), "v1:n:account"),
            ],
        ],
        &format!("v1:s:result:{}", r.confirmation.as_str()),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn delivery_label(status: PostStatus) -> &'static str {
    match status {
        PostStatus::Sent => ja!("settlement.delivery_sent"),
        PostStatus::Pending => ja!("settlement.delivery_pending"),
        PostStatus::Sending | PostStatus::Failed => ja!("settlement.delivery_unknown"),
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
            &format!("v1:s:result:{}:0", r.confirmation.as_str()),
        )]],
    );
    validate_message(&v)?;
    Ok(v)
}

pub mod route;

pub fn problem_screen(route: &str, text: &str) -> Value {
    use crate::discord::COLOR_DANGER;
    let mut buttons = vec![primary_button(ja!("settlement.recalculate"), "v1:s:new")];
    if route.starts_with("result:") || route.starts_with("confirm:") {
        buttons.push(button(ja!("result.recheck"), &format!("v1:s:{route}")));
    }
    embed_message(
        ja!("message.error_title"),
        text,
        COLOR_DANGER,
        vec![
            buttons,
            vec![button(ja!("menu.back_to_account"), "v1:n:account")],
        ],
    )
}
