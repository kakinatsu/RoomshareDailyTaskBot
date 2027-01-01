//! 下書きと確認の画面。登録・訂正・取消を確定する前に出す。
use super::change::change_confirmation_body;
use super::route::{
    confirm_id, mutation_id, open_id, prepare_id, BrowseRoute, DraftMutation, MutationInput,
    RecordDetailView,
};
use super::summary::{adjustment_summary, date_line, split_label, summary};
use super::{invalid, progress};
use crate::amount::grouped_number;
use crate::discord::route::RouteInput;
use crate::discord::validation::validate_message;
use crate::discord::{
    button, danger_button, embed_message, message_rows, paged_embed_message, primary_button,
    success_button, COLOR_CONFIRM, COLOR_DANGER,
};
use crate::error::{Text, UiResult};
use roomshare_application::ids::SessionId;
use roomshare_application::record::{Preview, RecordForm};
use roomshare_dialogue::draft::DraftGuard;
use roomshare_dialogue::record::flow::{DraftScreen, Entry};
use roomshare_dialogue::record::{Confirmation, Draft, FormSession, Stage};
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordFamily;
use serde_json::{json, Value};

/// 取消の理由の選択肢。「その他」は理由を書くフォームを開き、ほかはすぐに取消の確認を出す。
pub fn cancel_choice(choices: &[(ReasonPreset, FormSession)]) -> Value {
    let buttons = choices
        .iter()
        .map(|(preset, s)| match preset {
            ReasonPreset::Mistake => button(
                ja!("change.mistake"),
                &BrowseRoute::CancelPick(s.id.clone()).custom_id(),
            ),
            ReasonPreset::FullRefund => button(
                ja!("change.full_refund"),
                &BrowseRoute::CancelPick(s.id.clone()).custom_id(),
            ),
            ReasonPreset::NoCharge => button(
                ja!("change.no_charge"),
                &BrowseRoute::CancelPick(s.id.clone()).custom_id(),
            ),
            ReasonPreset::Other => button(ja!("change.other"), &open_id(&s.id)),
        })
        .collect();
    let back = choices
        .first()
        .and_then(|(_, s)| s.change.as_ref())
        .map(|ch| {
            button(
                ja!("change.back_detail"),
                &BrowseRoute::detail(&ch.record, RecordDetailView::Top).custom_id(),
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
            Ok(c) => confirmation_page(c, &d.basic, d.numbers.as_ref(), d.page),
            Err(reason) => input_summary(&d.draft, reason.text(), &d.basic, d.numbers.as_ref()),
        }?;
        let row = screen["components"]
            .as_array_mut()
            .and_then(|rows| {
                rows.iter_mut().find(|row| {
                    row["components"].as_array().is_some_and(|buttons| {
                        buttons
                            .iter()
                            .any(|b| b["custom_id"] == open_id(&d.basic.id))
                    })
                })
            })
            .and_then(|row| row["components"].as_array_mut())
            .ok_or_else(invalid)?;
        if let Some(s) = &d.conditions {
            row.push(button(ja!("expense.edit_conditions"), &open_id(&s.id)));
        }
        if let Some(details) = &d.details {
            row.push(button(ja!("expense.details"), &open_id(&details.id)));
        }
        if let Some(s) = &d.reason {
            row.push(button(ja!("change.reason_button"), &open_id(&s.id)));
        }
        validate_message(&screen)?;
        Ok(screen)
    };
    render().unwrap_or_else(|reason| progress(&d.entry, reason.text()))
}

pub fn draft_choice(d: &Draft) -> Value {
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
                &prepare_id(&Entry::Known(d.guard().clone(), Stage::Basic)),
            )],
            vec![danger_button(
                ja!("draft.replace"),
                &mutation_button_id(DraftMutation::Replace, d.guard()),
            )],
        ],
    )
}

pub fn change_draft_choice(d: &Draft, session: &SessionId) -> Value {
    let mut v = draft_choice(d);
    v["components"][1]["components"][0]["custom_id"] =
        json!(BrowseRoute::Replace(session.clone()).custom_id());
    v
}

fn mutation_button_id(action: DraftMutation, guard: &DraftGuard) -> String {
    let input = MutationInput {
        guard: guard.clone(),
        request: None,
    };
    mutation_id(action, &input)
}

fn discard_button(g: &DraftGuard) -> Value {
    danger_button(
        ja!("draft.discard"),
        &mutation_button_id(DraftMutation::Discard, g),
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
                    vec![button(ja!("expense.edit"), &open_id(&basic.id))],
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
            &open_id(&s.id),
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
            vec![button(ja!("expense.edit"), &open_id(&basic.id))],
            vec![discard_button(d.guard())],
        ],
    );
    validate_message(&v)?;
    Ok(v)
}

pub fn confirmation(
    c: &Confirmation,
    basic: &FormSession,
    numbers: Option<&FormSession>,
) -> UiResult<Value> {
    confirmation_page(c, basic, numbers, 0)
}

pub fn confirmation_page(
    c: &Confirmation,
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
    let prepared = c.prepared_at().ok_or_else(invalid)?;
    let mut text = if let Some(ch) = c.target() {
        change_confirmation_body(ch, c.preview(), prepared)?
    } else {
        summary(c.preview())?
    };
    if c.target().is_none()
        && c.recurring().is_none()
        && c.preview().family() == RecordFamily::Expense
    {
        text.push_str(&date_line(c.preview(), prepared));
    }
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
    let mut edits = vec![button(ja!("expense.edit"), &open_id(&basic.id))];
    if let Some(s) = numbers {
        edits.push(button(ja!("expense.edit_numbers"), &open_id(&s.id)));
    }
    let result = paged_embed_message(
        title,
        &text,
        COLOR_CONFIRM,
        Some(success_button(
            if c.target().is_some() {
                ja!("change.confirm_correct")
            } else {
                ja!("expense.confirm")
            },
            &confirm_id(&RouteInput::Valid(c.id().clone())),
        )),
        vec![edits, vec![discard_button(c.guard())]],
        |page| BrowseRoute::preview(c.id(), page).custom_id(),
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
            summary =
                change_confirmation_body(ch, c.preview(), c.prepared_at().ok_or_else(invalid)?)?
        ),
        COLOR_DANGER,
        Some(danger_button(
            ja!("change.confirm_cancel"),
            &confirm_id(&RouteInput::Valid(c.id().clone())),
        )),
        vec![vec![button(
            ja!("change.back_detail"),
            &BrowseRoute::detail(&ch.record, RecordDetailView::Top).custom_id(),
        )]],
        |page| BrowseRoute::preview(c.id(), page).custom_id(),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
