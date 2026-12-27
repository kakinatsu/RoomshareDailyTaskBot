//! 下書きと確認の画面。登録・訂正・取消を確定する前に出す。
use super::change::change_confirmation_body;
use super::summary::{adjustment_summary, split_label, summary};
use super::{entry_code, guard_code, invalid, progress};
use crate::amount::grouped_number;
use crate::discord::validation::validate_message;
use crate::discord::{
    button, danger_button, embed_message, message_rows, paged_embed_message, primary_button,
    success_button, COLOR_CONFIRM, COLOR_DANGER,
};
use crate::error::{Text, UiResult};
use roomshare_application::draft::DraftGuard;
use roomshare_application::ids::SessionId;
use roomshare_application::record::flow::DraftScreen;
use roomshare_application::record::{Confirmation, Draft, FormSession, Preview, RecordForm, Stage};
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use serde_json::{json, Value};

/// 取消の理由の選択肢。「その他」は理由を書くフォームを開き、ほかはすぐに取消の確認を出す。
pub fn cancel_choice(choices: &[(ReasonPreset, FormSession)]) -> Value {
    let buttons = choices
        .iter()
        .map(|(preset, s)| match preset {
            ReasonPreset::Mistake => {
                button(ja!("change.mistake"), &format!("v1:e:cancel_pick:{}", s.id))
            }
            ReasonPreset::FullRefund => button(
                ja!("change.full_refund"),
                &format!("v1:e:cancel_pick:{}", s.id),
            ),
            ReasonPreset::NoCharge => button(
                ja!("change.no_charge"),
                &format!("v1:e:cancel_pick:{}", s.id),
            ),
            ReasonPreset::Other => button(ja!("change.other"), &format!("v1:o:{}", s.id)),
        })
        .collect();
    let back = choices
        .first()
        .and_then(|(_, s)| s.change.as_ref())
        .map(|ch| {
            button(
                ja!("change.back_detail"),
                &format!("v1:e:detail:{}", ch.record.as_str()),
            )
        });
    message_rows(
        ja!("change.cancel_choice"),
        vec![buttons, back.into_iter().collect()],
    )
}

/// 取消の理由の選択肢を選んだときの、理由の本文（ボタンの文言と同じ）。「その他」は空。
pub fn preset_reason(preset: ReasonPreset) -> String {
    match preset {
        ReasonPreset::Mistake => ja!("change.mistake").into(),
        ReasonPreset::FullRefund => ja!("change.full_refund").into(),
        ReasonPreset::NoCharge => ja!("change.no_charge").into(),
        ReasonPreset::Other => String::new(),
    }
}

/// 下書きの画面。確認を出せたら確認、出せなければ入力のまとめ。続きのフォームを開くボタンを足す。
/// 画面に収まらなければ、準備し直す入口を出す。
pub fn draft_screen(d: &DraftScreen) -> Value {
    let render = || -> UiResult<Value> {
        let mut screen = match &d.confirmation {
            Ok(c) => confirmation_page(c, c.id().as_str(), &d.basic, d.numbers.as_ref(), d.page),
            Err(reason) => input_summary(&d.draft, reason.text(), &d.basic, d.numbers.as_ref()),
        }?;
        let row = screen["components"]
            .as_array_mut()
            .and_then(|rows| {
                rows.iter_mut().find(|row| {
                    row["components"].as_array().is_some_and(|buttons| {
                        buttons
                            .iter()
                            .any(|b| b["custom_id"] == format!("v1:o:{}", d.basic.id))
                    })
                })
            })
            .and_then(|row| row["components"].as_array_mut())
            .ok_or_else(invalid)?;
        if let Some(details) = &d.details {
            row.push(button(
                ja!("expense.details"),
                &format!("v1:o:{}", details.id),
            ));
        }
        if let Some(s) = &d.reason {
            row.push(button(
                ja!("change.reason_button"),
                &format!("v1:o:{}", s.id),
            ));
        }
        validate_message(&screen)?;
        Ok(screen)
    };
    render().unwrap_or_else(|reason| progress(&entry_code(&d.entry), reason.text()))
}

pub fn draft_choice(d: &Draft) -> Value {
    let code = guard_code(d.guard());
    embed_message(
        ja!("draft.choice.title"),
        &ja!(
            "draft.choice.body",
            title = match d.input() {
                RecordForm::Adjustment(_) => ja!("adjustment.open"),
                RecordForm::Expense(f) | RecordForm::Recurring(_, f) => &f.title,
            }
        ),
        COLOR_CONFIRM,
        vec![
            vec![primary_button(
                ja!("draft.resume"),
                &format!("v1:r:d:{code}:basic"),
            )],
            vec![danger_button(
                ja!("draft.replace"),
                &format!("v1:u:replace:{code}"),
            )],
        ],
    )
}

pub fn change_draft_choice(d: &Draft, session: &SessionId) -> Value {
    let mut v = draft_choice(d);
    v["components"][1]["components"][0]["custom_id"] =
        json!(format!("v1:e:replace:{}", session.as_str()));
    v
}

fn discard_button(g: &DraftGuard) -> Value {
    danger_button(
        ja!("draft.discard"),
        &format!("v1:u:discard:{}", guard_code(g)),
    )
}

pub fn input_summary(
    d: &Draft,
    reason: &str,
    basic: &FormSession,
    numbers: Option<&FormSession>,
) -> UiResult<Value> {
    let form = match d.input() {
        RecordForm::Adjustment(a) => {
            let screen = embed_message(
                ja!("expense.input_summary.title"),
                &format!("{}\n{}", adjustment_summary(a, &basic.members), reason),
                COLOR_CONFIRM,
                vec![
                    vec![button(ja!("expense.edit"), &format!("v1:o:{}", basic.id))],
                    vec![discard_button(d.guard())],
                ],
            );
            return Ok(screen);
        }
        RecordForm::Expense(f) | RecordForm::Recurring(_, f) => f,
    };
    let names: Vec<_> = form
        .participants
        .iter()
        .map(|id| {
            let name = basic
                .members
                .iter()
                .find(|m| m.id().as_str() == id)
                .map(|m| {
                    crate::member_display::name(
                        m.id(),
                        m.name().as_str(),
                        basic
                            .members
                            .iter()
                            .filter(|m| form.participants.iter().any(|id| id == m.id().as_str()))
                            .map(|m| (m.id(), m.name().as_str())),
                    )
                })
                .unwrap_or_else(|| id.clone());
            let value = if form.split == Some(SplitMethod::Share(ShareSplit::Ratio)) {
                form.ratios.get(id)
            } else {
                form.amounts.get(id)
            };
            ja!(
                "expense.input_summary.person",
                name = name,
                value = value
                    .map(String::as_str)
                    .unwrap_or(ja!("draft.not_entered"))
            )
        })
        .collect();
    let mut buttons = vec![];
    if let Some(s) = numbers {
        buttons.push(primary_button(
            if s.stage == Stage::Ratio {
                ja!("expense.ratio_input")
            } else {
                ja!("expense.amounts_input")
            },
            &format!("v1:o:{}", s.id),
        ));
    }
    let v = embed_message(
        ja!("expense.input_summary.title"),
        &ja!(
            "expense.input_summary.body",
            amount = grouped_number(&form.amount),
            method = split_label(form.split),
            people = names.join("\n"),
            reason = reason,
            title = form.title
        ),
        COLOR_CONFIRM,
        vec![
            buttons,
            vec![button(ja!("expense.edit"), &format!("v1:o:{}", basic.id))],
            vec![discard_button(d.guard())],
        ],
    );
    validate_message(&v)?;
    Ok(v)
}

pub fn confirmation(
    c: &Confirmation,
    confirmation_ref: &str,
    basic: &FormSession,
    numbers: Option<&FormSession>,
) -> UiResult<Value> {
    confirmation_page(c, confirmation_ref, basic, numbers, 0)
}

pub fn confirmation_page(
    c: &Confirmation,
    confirmation_ref: &str,
    basic: &FormSession,
    numbers: Option<&FormSession>,
    page: usize,
) -> UiResult<Value> {
    let title = if c.target().is_some() {
        ja!("change.confirmation.title")
    } else {
        match c.preview() {
            Preview::Expense { .. } => ja!("expense.confirmation.title"),
            Preview::Adjustment { .. } => ja!("adjustment.confirmation.title"),
        }
    };
    let mut text = if let Some(ch) = c.target() {
        change_confirmation_body(ch, c.preview())?
    } else {
        summary(c.preview())?
    };
    if let Some(o) = c.recurring() {
        text.push_str("\n\n");
        text.push_str(&ja!(
            "expense.target",
            occurrence = crate::billing::occurrence_period(o)?
        ));
    }
    text = match c.preview() {
        Preview::Expense { .. } => ja!("expense.confirmation.body", summary = text),
        Preview::Adjustment { .. } => ja!("adjustment.confirmation.body", summary = text),
    };
    let mut edits = vec![button(ja!("expense.edit"), &format!("v1:o:{}", basic.id))];
    if let Some(s) = numbers {
        edits.push(button(
            ja!("expense.edit_numbers"),
            &format!("v1:o:{}", s.id),
        ));
    }
    let result = paged_embed_message(
        title,
        &text,
        COLOR_CONFIRM,
        vec![
            vec![success_button(
                if c.target().is_some() {
                    ja!("change.confirm_correct")
                } else {
                    ja!("expense.confirm")
                },
                &format!("v1:u:confirm:{confirmation_ref}"),
            )],
            edits,
            vec![discard_button(c.guard())],
        ],
        |page| format!("v1:e:preview:{}:{page}", c.id().as_str()),
        page,
    );
    validate_message(&result)?;
    Ok(result)
}

pub fn cancel_confirmation(c: &Confirmation) -> UiResult<Value> {
    cancel_confirmation_page(c, 0)
}

pub fn cancel_confirmation_page(c: &Confirmation, page: usize) -> UiResult<Value> {
    let ch = c.target().ok_or_else(invalid)?;
    let v = paged_embed_message(
        ja!("change.cancel_title"),
        &ja!(
            "adjustment.confirmation.body",
            summary = change_confirmation_body(ch, c.preview())?
        ),
        COLOR_DANGER,
        vec![
            vec![danger_button(
                ja!("change.confirm_cancel"),
                &format!("v1:u:confirm:{}", c.id().as_str()),
            )],
            vec![button(
                ja!("change.back_detail"),
                &format!("v1:e:detail:{}", ch.record.as_str()),
            )],
        ],
        |page| format!("v1:e:preview:{}:{page}", c.id().as_str()),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
