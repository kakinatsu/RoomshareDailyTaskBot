//! 立替・残高調整の画面（Discord のメッセージとフォーム）。
//!
//! アプリ層の値（`roomshare_application::record`）と手順の結果（[`RecordScreen`]）を受けて JSON を作るだけで、
//! 時計も保存先も使わない。
use crate::amount::emphasized;
pub use crate::amount::{grouped_number, mixed, yen};
pub use crate::discord::{button, disabled, message, problem};
use crate::discord::{
    embed_message, message_rows, paged_embed_message, primary_button, COLOR_ACCOUNTING,
    COLOR_CONFIRM, COLOR_DANGER,
};
use crate::error::{Problem, UiResult};
use roomshare_application::draft::DraftGuard;
use roomshare_application::error::*;
pub use roomshare_application::ids::SessionId;
use roomshare_application::record::flow::{Entry, RecordScreen};
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::*;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::ExpenseForm;
use roomshare_domain::ledger::{RecordFamily, RecordNo};
use roomshare_domain::time::Timestamp;
use serde_json::Value;

mod change;
mod confirmation;
mod form;
mod menu;
mod post;
pub mod route;
mod summary;

use change::change_confirmation_body;
pub use change::{change_kind, reason_line};
pub use confirmation::{
    cancel_choice, cancel_confirmation, cancel_confirmation_page, change_draft_choice,
    confirmation, confirmation_page, draft_choice, draft_screen, input_summary, preset_reason,
};
pub use form::{modal, parse, reason_text};
pub use menu::{account, menu, temporary};
pub use post::{change_post, public_post};
pub use summary::summary;
pub(crate) use summary::summary_details;

/// 準備を開くボタンに書く、どの画面から始めるか。
pub fn entry_code(entry: &Entry) -> String {
    match entry {
        Entry::New => "new".into(),
        Entry::Adjustment(None) => "adjust".into(),
        Entry::Adjustment(Some(id)) => format!("adjust:{}", id.as_str()),
        Entry::Change(id, intent) => format!(
            "change:{}:{}",
            id.as_str(),
            match intent {
                ChangeIntent::Cancel => "cancel",
                ChangeIntent::Correct => "correct",
            }
        ),
        Entry::Resume => "resume".into(),
        Entry::Known(g, s) => format!("d:{}:{s}", guard_code(g), s = stage_code(*s)),
    }
}

pub fn screen(screen: RecordScreen<Problem>) -> UiResult<Value> {
    match screen {
        RecordScreen::DraftChoice(d) => Ok(draft_choice(&d)),
        RecordScreen::ChangeDraftChoice { draft, session } => {
            Ok(change_draft_choice(&draft, &session.id))
        }
        RecordScreen::CancelChoice(choices) => Ok(cancel_choice(&choices)),
        RecordScreen::Ready(session) => Ok(ready(&session)),
        RecordScreen::Draft(d) => Ok(draft_screen(&d)),
        RecordScreen::Progress { entry, problem } => {
            Ok(progress(&entry_code(&entry), problem.text()))
        }
        RecordScreen::CancelConfirmation { confirmation, page } => {
            cancel_confirmation_page(&confirmation, page)
        }
        RecordScreen::Result(r) => Ok(result(&r)),
        RecordScreen::Discarded => Ok(message(
            ja!("draft.discarded"),
            vec![button(ja!("menu.back_to_home"), "v1:n:home")],
        )),
    }
}

/// フォームの段の、ボタンに書く名前。
pub fn stage_code(stage: Stage) -> &'static str {
    match stage {
        Stage::Basic => "basic",
        Stage::Ratio => "ratio",
        Stage::Amounts => "amounts",
        Stage::Details => "details",
        Stage::Reason => "reason",
        Stage::CancelOther => "cancel_other",
        Stage::Replace => "replace",
    }
}

/// 下書きの版の、ボタンに書く形（`{下書き}:{版}`）。
pub fn guard_code(g: &DraftGuard) -> String {
    format!("{}:{}", g.draft().as_str(), g.revision().get())
}

/// 記録の表示の番号（E-n・A-n）。
pub fn record_label(family: RecordFamily, no: RecordNo) -> String {
    match family {
        RecordFamily::Expense => format!("E-{}", no.get()),
        RecordFamily::Adjustment => format!("A-{}", no.get()),
    }
}

/// 受領の記録の番号。番号がまだなければ、確認の名前から作った仮の番号。
pub fn receipt_label(r: &Receipt) -> String {
    match r.no() {
        Some(no) => record_label(r.family(), no),
        None => format!("E-{}", r.confirmation.as_str()),
    }
}

/// 秒（Discord の時刻の表示 `<t:秒>` に使う）。
pub fn seconds(t: Timestamp) -> u64 {
    t.as_unix_millis().unwrap_or(0) / 1000
}

fn invalid() -> Problem {
    Problem::App(AppError::Storage(StorageError::InvalidData))
}

/// 立替の入力。残高調整なら `None`。
fn expense_form(input: &RecordForm) -> Option<&ExpenseForm> {
    match input {
        RecordForm::Expense(f) | RecordForm::Recurring(_, f) => Some(f),
        RecordForm::Adjustment(_) => None,
    }
}

/// 確認の内容の、立替の入力。残高調整なら保存内容の誤り。
fn expense_of(p: &Preview) -> UiResult<(&roomshare_domain::expense::Expense, &str)> {
    match p {
        Preview::Expense { expense, payer, .. } => Ok((expense, payer.as_str())),
        Preview::Adjustment { .. } => Err(invalid()),
    }
}

pub(crate) fn amount_text(p: &Preview) -> String {
    match p {
        Preview::Expense { expense, .. } => expense.terms().amount().as_integer().to_string(),
        Preview::Adjustment { adjustment, .. } => {
            adjustment.terms().amount().as_integer().to_string()
        }
    }
}

pub fn progress(entry: &str, reason: &str) -> Value {
    // DBを読む前に分かる操作だけを示す。既知の下書きの続きも再開として扱う。
    let operation = match entry.split(':').next() {
        Some("new") => ja!("expense.register"),
        Some("adjust") => ja!("adjustment.open"),
        Some("change") => ja!("preparation.change"),
        _ => ja!("menu.resume_draft"),
    };
    let mut content = ja!("preparation.progress", operation = operation);
    if !reason.is_empty() {
        content.push('\n');
        content.push_str(reason);
    }
    let rows = vec![vec![
        button(ja!("preparation.recheck"), &format!("v1:r:{entry}")),
        button(ja!("preparation.leave"), "v1:n:home"),
    ]];
    if !reason.is_empty() {
        return embed_message(ja!("message.error_title"), &content, COLOR_DANGER, rows);
    }
    message_rows(&content, rows)
}

pub fn ready(session: &FormSession) -> Value {
    message_rows(
        match session.input {
            RecordForm::Adjustment(_) => ja!("adjustment.ready"),
            RecordForm::Expense(_) | RecordForm::Recurring(_, _) => ja!("preparation.ready"),
        },
        vec![vec![
            primary_button(ja!("form.open"), &format!("v1:o:{}", session.id)),
            button(ja!("preparation.leave"), "v1:n:home"),
        ]],
    )
}

pub fn open_retry(id: &str) -> Value {
    message_rows(
        ja!("preparation.retry_title"),
        vec![vec![primary_button(
            ja!("form.retry_open"),
            &format!("v1:o:{id}"),
        )]],
    )
}

pub fn result(r: &Receipt) -> Value {
    let mut buttons = vec![button(
        ja!("expense.detail"),
        &format!("v1:e:detail:{}", r.record().as_str()),
    )];
    if r.delivery != Delivery::Sent {
        buttons.push(primary_button(
            ja!("result.recheck"),
            &format!("v1:u:confirm:{}", r.confirmation.as_str()),
        ));
    }
    buttons.push(button(ja!("menu.back_to_home"), "v1:n:home"));
    let target = match &r.preview {
        Preview::Expense { expense, .. } => ja!(
            "result.target",
            amount = grouped_number(&amount_text(&r.preview)),
            title = expense.title()
        ),
        Preview::Adjustment { .. } => ja!(
            "result.target",
            amount = grouped_number(&amount_text(&r.preview)),
            title = ja!("adjustment.open")
        ),
    };
    let kind = r
        .change()
        .map(change_kind)
        .unwrap_or(ja!("expense.registered"));
    if r.delivery == Delivery::Sent {
        message_rows(
            &ja!(
                "result.sent",
                delivery = delivery_text(r.delivery),
                kind = kind,
                target = target
            ),
            vec![buttons],
        )
    } else {
        embed_message(
            &ja!("result.unsent_title", kind = kind),
            &ja!(
                "result.unsent_body",
                delivery = delivery_text(r.delivery),
                target = target
            ),
            COLOR_CONFIRM,
            vec![buttons],
        )
    }
}

pub fn balances(people: &[BalanceRow]) -> Value {
    embed_message(
        ja!("balance.title"),
        &ja!(
            "balance.body",
            people = if people.is_empty() {
                ja!("member.none").into()
            } else {
                people
                    .iter()
                    .map(|BalanceRow { member: m, amount }| {
                        ja!(
                            "balance.person",
                            amount = emphasized(&grouped_number(&yen(amount, true))),
                            name = crate::member_display::name(
                                m.id(),
                                m.name().as_str(),
                                people
                                    .iter()
                                    .map(|row| (row.member.id(), row.member.name().as_str()))
                            )
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        ),
        COLOR_ACCOUNTING,
        vec![
            vec![primary_button(ja!("balance.settle"), "v1:s:new")],
            vec![button(ja!("menu.back_to_account"), "v1:n:account")],
        ],
    )
}

pub fn change_event_detail(r: &Receipt, page: usize) -> UiResult<Value> {
    let ch = r.change().ok_or_else(invalid)?;
    Ok(paged_embed_message(
        ja!("change.event_detail"),
        &ja!(
            "change.event_body",
            kind = change_kind(ch),
            summary = change_confirmation_body(ch, &r.preview)?
        ),
        COLOR_ACCOUNTING,
        vec![vec![button(
            ja!("change.back_detail"),
            &format!("v1:e:detail:{}", r.record().as_str()),
        )]],
        &format!("v1:e:event:{}", r.confirmation.as_str()),
        page,
    ))
}

pub fn actor(actor: roomshare_domain::Actor) -> String {
    match actor {
        roomshare_domain::Actor::Member(id) => format!("<@{id}>"),
        roomshare_domain::Actor::Recurring => ja!("billing.automatic").into(),
    }
}

pub fn delivery_text(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::Sent => ja!("delivery.sent"),
        Delivery::Pending => ja!("delivery.pending"),
        Delivery::Failed => ja!("delivery.failed"),
        Delivery::Sending => ja!("delivery.unknown"),
    }
}

pub fn recheck(text: &str, retry_id: &str) -> Value {
    message(
        text,
        vec![
            button(ja!("result.recheck"), retry_id),
            button(ja!("menu.back_to_home"), "v1:n:home"),
        ],
    )
}

pub fn recheck_timeout(retry_id: &str) -> Value {
    recheck(ja!("preparation.timeout"), retry_id)
}

pub fn confirm_recheck(text: &str, cid: &str) -> Value {
    recheck(text, &format!("v1:u:confirm:{cid}"))
}
