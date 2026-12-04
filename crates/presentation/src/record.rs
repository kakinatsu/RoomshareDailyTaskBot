//! 立替・残高調整の画面（Discord のメッセージとフォーム）と、フォームから届いた値の厳密な読み取り。
//!
//! アプリ層の値（`roomshare_application::record`）と手順の結果（[`RecordScreen`]）を受けて JSON を作るだけで、
//! 時計も保存先も使わない。
use crate::amount::emphasized;
pub use crate::amount::{grouped_number, mixed, yen};
pub use crate::discord::{button, disabled, message, problem};
use crate::discord::{
    danger_button, embed_message, message_rows, primary_button, success_button, text_parts,
    COLOR_ACCOUNTING, COLOR_CONFIRM, COLOR_DANGER, COLOR_SUCCESS,
};
use crate::error::{Problem, Text, UiResult};
use crate::member_display::label as member_label;
use roomshare_application::draft::DraftGuard;
use roomshare_application::error::*;
pub use roomshare_application::ids::SessionId;
use roomshare_application::record::flow::{DraftScreen, Entry, RecordScreen};
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::*;
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordFamily, RecordNo};
use roomshare_domain::time::Timestamp;
use roomshare_domain::MemberId;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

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

/// 理由の欄の本文（前後の空白を除く）。欄がなければ `None`。
pub fn reason_text(data: &Value) -> Option<String> {
    data["components"][0]["component"]["value"]
        .as_str()
        .map(|v| v.trim().to_string())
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

fn change_label(ch: &Change) -> String {
    record_label(ch.family(), ch.no)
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

fn split_choice(method: SplitMethod) -> &'static str {
    match method {
        SplitMethod::Share(ShareSplit::Equal) => "equal",
        SplitMethod::Share(ShareSplit::Ratio) => "ratio",
        SplitMethod::Amounts => "amounts",
    }
}

fn parse_split_choice(value: &str) -> Option<SplitMethod> {
    match value {
        "equal" => Some(SplitMethod::Share(ShareSplit::Equal)),
        "ratio" => Some(SplitMethod::Share(ShareSplit::Ratio)),
        "amounts" => Some(SplitMethod::Amounts),
        _ => None,
    }
}

fn split_label(split: Option<SplitMethod>) -> &'static str {
    match split {
        Some(SplitMethod::Share(ShareSplit::Ratio)) => ja!("expense.split.ratio"),
        Some(SplitMethod::Amounts) => ja!("expense.split.amounts"),
        Some(SplitMethod::Share(ShareSplit::Equal)) | None => ja!("expense.split.equal"),
    }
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

pub fn paged_message(content: &str, mut buttons: Vec<Value>, route: &str, page: usize) -> Value {
    if content.encode_utf16().count() <= 5500 {
        return message(content, buttons);
    }
    let mut pages = vec![];
    let mut part = String::new();
    let mut units = 0;
    for line in content.split_inclusive('\n') {
        let length = line.encode_utf16().count();
        if !part.is_empty() && units + length > 5000 {
            pages.push(part);
            part = String::new();
            units = 0;
        }
        units += length;
        part.push_str(line);
    }
    pages.push(part);
    let page = page.min(pages.len() - 1);
    if page + 1 < pages.len() {
        buttons.retain(|b| {
            !b["custom_id"].as_str().is_some_and(|id| {
                id.starts_with("v1:u:confirm:") || id.starts_with("v1:s:confirm:")
            })
        });
        buttons.push(button(ja!("change.next"), &format!("{route}:{}", page + 1)));
    }
    if page > 0 {
        buttons.push(button(
            ja!("change.previous"),
            &format!("{route}:{}", page - 1),
        ));
    }
    message(
        &format!(
            "{}\n{}",
            ja!("message.page", count = pages.len(), page = page + 1),
            pages[page]
        ),
        buttons,
    )
}
pub fn menu() -> Value {
    message_rows(
        ja!("menu.home_title"),
        vec![
            vec![
                primary_button(ja!("task.tasks"), "v1:t:menu"),
                primary_button(ja!("menu.accounting"), "v1:n:account"),
            ],
            vec![button(ja!("menu.resume_draft"), "v1:r:resume")],
        ],
    )
}
pub fn account() -> Value {
    message_rows(
        ja!("menu.account_title"),
        vec![
            vec![
                primary_button(ja!("menu.temporary_payments"), "v1:n:temporary"),
                primary_button(ja!("menu.balances"), "v1:e:balances"),
            ],
            vec![
                button(ja!("billing.list_title"), "v1:b:list:0"),
                button(ja!("accounting.history"), "v1:e:history:0"),
            ],
            vec![button(ja!("menu.back_to_home"), "v1:n:home")],
        ],
    )
}
pub fn temporary() -> Value {
    message_rows(
        ja!("menu.temporary_title"),
        vec![
            vec![
                primary_button(ja!("expense.register"), "v1:r:new"),
                button(ja!("adjustment.open"), "v1:r:adjust"),
            ],
            vec![button(ja!("menu.back_to_account"), "v1:n:account")],
        ],
    )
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
fn option(label: &str, value: &str, selected: bool) -> Value {
    json!({"label":label,"value":value,"default":selected})
}
/// 入力の候補の並び。参加中の人を先に、停止中の人を最後に示す。
fn candidates(members: &[Member]) -> impl Iterator<Item = &Member> {
    members
        .iter()
        .filter(|m| m.is_active())
        .chain(members.iter().filter(|m| !m.is_active()))
}
fn preview_name(p: &Preview, id: &MemberId, name: &str) -> String {
    crate::member_display::name(
        id,
        name,
        p.people().into_iter().map(|p| (p.id(), p.name().as_str())),
    )
}
fn label(text: &str, component: Value) -> Value {
    json!({"type":18,"label":text,"component":component})
}
fn text(id: &str, value: &str, max: usize) -> Value {
    let mut c = json!({"type":4,"custom_id":id,"style":1,"required":true,"max_length":max});
    if id == "amount" {
        c["placeholder"] = json!(ja!("form.amount_example"));
    }
    if !value.is_empty() {
        c["value"] = json!(value);
    }
    c
}
pub fn modal(s: &FormSession) -> UiResult<Value> {
    let input = &s.input;
    let text_stage = match s.stage {
        Stage::Details => Some((
            "description",
            expense_form(input).map_or("", |f| f.description.as_str()),
            1000,
            ja!("expense.description_label"),
            ja!("expense.details"),
        )),
        Stage::Reason => Some((
            "reason",
            s.change.as_ref().map_or("", |ch| ch.reason.text.as_str()),
            200,
            ja!("change.reason_label"),
            ja!("change.reason_form"),
        )),
        Stage::CancelOther => Some((
            "reason",
            "",
            200,
            ja!("change.other_label"),
            ja!("change.other_form"),
        )),
        Stage::Basic | Stage::Ratio | Stage::Amounts | Stage::Replace => None,
    };
    if let Some((id, value, max, label_text, title)) = text_stage {
        let mut c = text(id, value, max);
        c["style"] = json!(2);
        c["required"] = json!(s.stage == Stage::CancelOther);
        let v = json!({"custom_id":format!("v1:m:{}",s.id),"title":title,"components":[label(label_text,c)]});
        validate_modal(&v)?;
        return Ok(v);
    }
    let form = match input {
        RecordForm::Adjustment(a) if s.stage == Stage::Basic => return adjustment_modal(s, a),
        RecordForm::Adjustment(_) => return Err(Problem::Ui(ja!("form.invalid_numbers_stage"))),
        RecordForm::Expense(f) | RecordForm::Recurring(_, f) => f,
    };
    if s.stage != Stage::Basic {
        if !matches!(s.stage, Stage::Ratio | Stage::Amounts)
            || form.participants.is_empty()
            || form.participants.len() > 5
        {
            return Err(Problem::Ui(ja!("form.invalid_numbers_stage")));
        }
        let ratio = s.stage == Stage::Ratio;
        let values = if ratio { &form.ratios } else { &form.amounts };
        let mut fields = vec![];
        for (index, id) in form.participants.iter().enumerate() {
            let m = s
                .members
                .iter()
                .find(|m| m.id().as_str() == id)
                .ok_or(Problem::Ui(ja!("form.members_changed")))?;
            let mut c = text(
                &format!("share{index}"),
                values.get(id).map(String::as_str).unwrap_or(""),
                if ratio { 101 } else { 100 },
            );
            c["required"] = json!(false);
            c["placeholder"] = json!(if ratio {
                ja!("form.ratio_example")
            } else {
                ja!("form.amount_example")
            });
            fields.push(label(&member_label(m, &s.members, 45), c));
        }
        let form = json!({"custom_id":format!("v1:m:{}",s.id),"title":if ratio {ja!("expense.ratio_input")}else{ja!("expense.amounts_input")},"components":fields});
        validate_modal(&form)?;
        return Ok(form);
    }
    // Discord の Checkbox Group は10件まで。
    if s.members.len() > 10 {
        return Err(Problem::Ui(ja!("member.too_many_for_form")));
    }
    let payer: Vec<_> = candidates(&s.members)
        .map(|m| {
            option(
                &member_label(m, &s.members, 100),
                m.id().as_str(),
                form.payer == m.id().as_str(),
            )
        })
        .collect();
    let people: Vec<_> = candidates(&s.members)
        .map(|m| {
            option(
                &member_label(m, &s.members, 100),
                m.id().as_str(),
                form.participants.iter().any(|p| p == m.id().as_str()),
            )
        })
        .collect();
    let splits = s
        .allowed_splits
        .iter()
        .map(|method| {
            option(
                match method {
                    SplitMethod::Share(ShareSplit::Ratio) => ja!("expense.split.ratio_option"),
                    SplitMethod::Amounts => ja!("expense.split.amounts_option"),
                    SplitMethod::Share(ShareSplit::Equal) => ja!("expense.split.equal_option"),
                },
                split_choice(*method),
                form.split == Some(*method),
            )
        })
        .collect::<Vec<_>>();
    let form = json!({"custom_id":format!("v1:m:{}",s.id),"title":ja!("expense.form_title"),"components":[
        label(ja!("expense.field.title"),text("title",&form.title,100)),
        label(ja!("expense.field.amount"),text("amount",&form.amount,100)),
        label(ja!("expense.field.payer"),json!({"type":3,"custom_id":"payer","options":payer,"min_values":1,"max_values":1})),
        label(ja!("expense.field.participants"),json!({"type":22,"custom_id":"participants","options":people,"required":false,"min_values":0,"max_values":s.members.len()})),
        label(ja!("expense.field.split"),json!({"type":3,"custom_id":"split","options":splits,"min_values":1,"max_values":1}))
    ]});
    validate_modal(&form)?;
    Ok(form)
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
        &format!("v1:e:preview:{}", c.id().as_str()),
        page,
    );
    validate_message(&result)?;
    Ok(result)
}

pub fn paged_embed_message(
    title: &str,
    text: &str,
    color: u32,
    mut rows: Vec<Vec<Value>>,
    route: &str,
    page: usize,
) -> Value {
    let title_units = title.encode_utf16().count();
    let heading_units = if title_units > 256 {
        title_units + 262
    } else {
        title_units
    };
    let pages = text_parts(
        text,
        5500.min(5900_usize.saturating_sub(heading_units).max(1)),
    );
    if pages.len() <= 1 {
        return embed_message(title, text, color, rows);
    }
    let page = page.min(pages.len() - 1);
    let mut navigation = vec![];
    if page + 1 < pages.len() {
        for row in &mut rows {
            row.retain(|b| {
                !b["custom_id"].as_str().is_some_and(|id| {
                    id.starts_with("v1:u:confirm:") || id.starts_with("v1:s:confirm:")
                })
            });
        }
        navigation.push(button(ja!("change.next"), &format!("{route}:{}", page + 1)));
    }
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &format!("{route}:{}", page - 1),
        ));
    }
    rows.push(navigation);
    embed_message(
        title,
        &format!(
            "{}\n{}",
            ja!("message.page", count = pages.len(), page = page + 1),
            pages[page]
        ),
        color,
        rows,
    )
}

fn ratio_suffix(form: &roomshare_domain::expense::Expense, id: &MemberId) -> String {
    if form.terms().allocation().method() != SplitMethod::Share(ShareSplit::Ratio) {
        return String::new();
    }
    match form
        .terms()
        .allocation()
        .ratio_weights()
        .and_then(|weights| weights.get(id))
    {
        Some(weight) => ja!(
            "expense.summary.weight",
            weight = weight.decimal_or_fraction()
        ),
        None => ja!("expense.summary.not_participating").into(),
    }
}
fn expense_person(p: &Preview, form: &roomshare_domain::expense::Expense, line: &Share) -> String {
    ja!(
        "expense.summary.person",
        delta = emphasized(&grouped_number(&yen(&line.delta, true))),
        name = preview_name(p, line.person.id(), line.person.name().as_str()),
        share = grouped_number(&yen(&line.share, false)),
        weight = ratio_suffix(form, line.person.id())
    )
}
pub fn summary(p: &Preview) -> UiResult<String> {
    let details = summary_details(p)?;
    Ok(match p {
        Preview::Expense { expense, .. } => ja!(
            "expense.summary.body",
            amount = grouped_number(&expense.terms().amount().as_integer().to_string()),
            details = details,
            title = expense.title()
        ),
        Preview::Adjustment { .. } => details,
    })
}
pub(crate) fn summary_details(p: &Preview) -> UiResult<String> {
    let (form, payer, lines) = match p {
        Preview::Adjustment {
            adjustment,
            reference,
            ..
        } => {
            let draft = AdjustmentDraft {
                form: adjustment.to_form(),
                reference: reference.clone(),
            };
            let members = p
                .people()
                .into_iter()
                .map(Person::as_member)
                .collect::<Vec<_>>();
            p.adjustment_lines()?;
            return Ok(adjustment_summary(&draft, &members));
        }
        Preview::Expense { expense, payer, .. } => (expense, payer, p.expense_lines()?),
    };
    let mut t = ja!(
        "expense.summary.details",
        payer_name = preview_name(p, form.terms().payer(), payer.as_str())
    );
    t.push('\n');
    for line in lines {
        t.push('\n');
        t.push_str(&expense_person(p, form, &line));
    }
    if !form.description().is_empty() {
        t.push_str(&ja!(
            "expense.description",
            description = form.description()
        ));
    }
    Ok(t)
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

pub fn public_post(r: &Receipt, by: roomshare_domain::Actor) -> UiResult<Value> {
    let (form, payer, lines) = match &r.preview {
        Preview::Adjustment { .. } => return adjustment_post(r, by),
        Preview::Expense { expense, payer, .. } => (expense, payer, r.preview.expense_lines()?),
    };
    let people = lines
        .iter()
        .map(|line| expense_person(&r.preview, form, line))
        .collect::<Vec<_>>()
        .join("\n");
    let title = ja!(
        "expense.public_post.title",
        amount = grouped_number(&form.terms().amount().as_integer().to_string()),
        title = form.title()
    );
    let mut description = ja!(
        "expense.public_post.body",
        actor = actor(by),
        payer_name = preview_name(&r.preview, form.terms().payer(), payer.as_str()),
        people = people,
        recorded_at = seconds(r.at)
    );
    if let Some(occurrence) = r.recurring {
        description = format!(
            "{}\n\n{description}",
            ja!(
                "expense.target",
                occurrence = crate::billing::occurrence_period(occurrence)?
            )
        );
    }
    let v = embed_message(
        &title,
        &description,
        COLOR_SUCCESS,
        vec![vec![button(
            ja!("expense.detail"),
            &format!("v1:e:detail:{}", r.record().as_str()),
        )]],
    );
    validate_message(&v)?;
    Ok(v)
}

pub fn wire_fields_valid(data: &Value) -> bool {
    let Some(fields) = data["components"].as_array() else {
        return false;
    };
    if fields.is_empty() || fields.len() > 5 {
        return false;
    }
    let mut ids = BTreeSet::new();
    fields.iter().all(|f| {
        let c = &f["component"];
        f["type"] == 18
            && c.is_object()
            && c["custom_id"].as_str().is_some_and(|id| {
                !id.is_empty() && id.is_ascii() && id.len() <= 100 && ids.insert(id)
            })
            && match c["type"].as_u64() {
                Some(4) => c["value"].is_string(),
                Some(3 | 22) => c["values"]
                    .as_array()
                    .is_some_and(|values| values.iter().all(Value::is_string)),
                _ => false,
            }
    })
}
/// フォームから届いた値を、入力にする。値の形だけを確かめる（規則は確認を出すときに確かめる）。
pub fn parse(s: &FormSession, data: &Value) -> UiResult<RecordForm> {
    let form = match &s.input {
        RecordForm::Adjustment(a) => {
            return match s.stage {
                Stage::Basic => parse_adjustment(s, a, data),
                Stage::Details => Err(Problem::Ui(ja!("form.invalid_field"))),
                Stage::Ratio
                | Stage::Amounts
                | Stage::Reason
                | Stage::CancelOther
                | Stage::Replace => {
                    // 残高調整には立替の項目がない。理由と数の段は、送られた値を形だけ確かめて読まない。
                    let expected = match s.stage {
                        Stage::Reason | Stage::CancelOther => [("reason".into(), 4)].into(),
                        Stage::Basic
                        | Stage::Ratio
                        | Stage::Amounts
                        | Stage::Details
                        | Stage::Replace => BTreeMap::new(),
                    };
                    fields(data, &expected)?;
                    Ok(s.input.clone())
                }
            };
        }
        RecordForm::Expense(f) | RecordForm::Recurring(_, f) => f,
    };
    let text_stage = matches!(s.stage, Stage::Reason | Stage::Details | Stage::CancelOther);
    let expected: BTreeMap<String, i64> = if text_stage {
        [(
            if s.stage == Stage::Details {
                "description"
            } else {
                "reason"
            }
            .into(),
            4,
        )]
        .into()
    } else if s.stage == Stage::Basic {
        [
            ("title", 4),
            ("amount", 4),
            ("payer", 3),
            ("participants", 22),
            ("split", 3),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v))
        .collect()
    } else {
        (0..form.participants.len())
            .map(|i| (format!("share{i}"), 4))
            .collect()
    };
    let values = fields(data, &expected)?;
    let value = |id: &str| {
        values[id]["value"]
            .as_str()
            .map(str::to_owned)
            .ok_or(Problem::Ui(ja!("form.missing_text")))
    };
    if text_stage {
        let mut input = form.clone();
        if s.stage == Stage::Details {
            input.description = value("description")?;
            if input.description.chars().count() > 1000 {
                return Err(Problem::Ui(ja!("form.input_too_long")));
            }
        }
        return Ok(s.input.with_expense(input));
    }
    if s.stage != Stage::Basic {
        let mut input = form.clone();
        let numbers = if s.stage == Stage::Ratio {
            &mut input.ratios
        } else {
            &mut input.amounts
        };
        for (index, id) in form.participants.iter().enumerate() {
            let v = value(&format!("share{index}"))?;
            if v.chars().count() > 101 {
                return Err(Problem::Ui(ja!("form.input_too_long")));
            }
            numbers.insert(id.clone(), v);
        }
        return Ok(s.input.with_expense(input));
    }
    let choices = |id: &str| -> UiResult<Vec<String>> {
        values[id]["values"]
            .as_array()
            .ok_or(Problem::Ui(ja!("form.missing_selection")))?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or(Problem::Ui(ja!("form.invalid_selection_type")))
            })
            .collect()
    };
    let payer = choices("payer")?;
    let participants = choices("participants")?;
    let split = choices("split")?;
    let allowed =
        |code: &str| parse_split_choice(code).is_some_and(|m| s.allowed_splits.contains(&m));
    if payer.len() != 1
        || split.len() != 1
        || !allowed(&split[0])
        || participants.iter().collect::<BTreeSet<_>>().len() != participants.len()
    {
        return Err(Problem::Ui(ja!("form.invalid_selection")));
    }
    if payer
        .iter()
        .chain(&participants)
        .any(|id| !s.members.iter().any(|m| m.id().as_str() == id))
    {
        return Err(Problem::Ui(ja!("form.selection_not_in_session")));
    }
    let title = value("title")?;
    let amount = value("amount")?;
    if title.chars().count() > 100 || amount.chars().count() > 100 {
        return Err(Problem::Ui(ja!("form.input_too_long")));
    }
    Ok(s.input.with_expense(ExpenseForm {
        description: form.description.clone(),
        title,
        amount,
        payer: payer[0].clone(),
        participants,
        split: parse_split_choice(&split[0]),
        ratios: form.ratios.clone(),
        amounts: form.amounts.clone(),
    }))
}

/// 届いた項目が、`expected`（ID と種類）とちょうど同じか。
fn fields<'a>(
    data: &'a Value,
    expected: &BTreeMap<String, i64>,
) -> UiResult<BTreeMap<&'a str, &'a Value>> {
    let items = data["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("form.invalid_structure")))?;
    let mut values = BTreeMap::new();
    for f in items {
        if f["type"] != 18 || !f["component"].is_object() {
            return Err(Problem::Ui(ja!("form.invalid_label")));
        }
        let c = &f["component"];
        let id = c["custom_id"]
            .as_str()
            .ok_or(Problem::Ui(ja!("form.missing_field_id")))?;
        if expected.get(id).copied() != c["type"].as_i64() || values.insert(id, c).is_some() {
            return Err(Problem::Ui(ja!("form.invalid_field")));
        }
    }
    if values.len() != expected.len() {
        return Err(Problem::Ui(ja!("form.missing_fields")));
    }
    Ok(values)
}

fn len(s: &Value, max: usize) -> bool {
    s.as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= max)
}
pub fn validate_message(v: &Value) -> UiResult<()> {
    let content = v["content"]
        .as_str()
        .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
    if content.encode_utf16().count() > 2000 {
        return Err(Problem::Ui(ja!("message.too_long")));
    }
    let mut embed_units = 0;
    let mut visible_embed = false;
    if let Some(embeds) = v.get("embeds") {
        let embeds = embeds
            .as_array()
            .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
        if embeds.len() > 10 {
            return Err(Problem::Ui(ja!("message.too_long")));
        }
        for embed in embeds {
            if !embed.is_object() {
                return Err(Problem::Ui(ja!("message.invalid_structure")));
            }
            let mut visible = false;
            for (field, limit) in [("title", 256), ("description", 4096)] {
                if let Some(value) = embed.get(field) {
                    let value = value
                        .as_str()
                        .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
                    let units = value.encode_utf16().count();
                    if units > limit {
                        return Err(Problem::Ui(ja!("message.too_long")));
                    }
                    embed_units += units;
                    visible |= !value.is_empty();
                }
            }
            for value in [
                embed["footer"]["text"].as_str(),
                embed["author"]["name"].as_str(),
            ]
            .into_iter()
            .flatten()
            {
                embed_units += value.encode_utf16().count();
            }
            if let Some(fields) = embed["fields"].as_array() {
                for field in fields {
                    for key in ["name", "value"] {
                        embed_units += field[key].as_str().unwrap_or("").encode_utf16().count();
                    }
                }
            }
            if !visible {
                return Err(Problem::Ui(ja!("message.invalid_structure")));
            }
            visible_embed = true;
        }
    }
    if content.is_empty() && !visible_embed {
        return Err(Problem::Ui(ja!("message.invalid_structure")));
    }
    if embed_units > 6000 {
        return Err(Problem::Ui(ja!("message.too_long")));
    }
    let rows = v["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
    let mut ids = BTreeSet::new();
    if rows.len() > 5 {
        return Err(Problem::Ui(ja!("message.invalid_structure")));
    }
    for row in rows {
        let cs = row["components"]
            .as_array()
            .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
        if row["type"] != 1 || cs.is_empty() || cs.len() > 5 {
            return Err(Problem::Ui(ja!("message.invalid_structure")));
        }
        for c in cs {
            if !len(&c["custom_id"], 100)
                || !c["custom_id"].as_str().is_some_and(str::is_ascii)
                || !ids.insert(c["custom_id"].as_str())
            {
                return Err(Problem::Ui(ja!("message.invalid_button")));
            }
            match c["type"].as_u64() {
                Some(2) if len(&c["label"], 80) => {}
                Some(3) if cs.len() == 1 => {
                    let options = c["options"]
                        .as_array()
                        .ok_or(Problem::Ui(ja!("message.invalid_button")))?;
                    let optional = |v: Option<&Value>, max| {
                        v.is_none_or(|v| {
                            v.as_str().is_some_and(|s| s.encode_utf16().count() <= max)
                        })
                    };
                    let mut values = BTreeSet::new();
                    if options.is_empty()
                        || options.len() > 25
                        || !optional(c.get("placeholder"), 150)
                        || !options.iter().all(|o| {
                            len(&o["label"], 100)
                                && len(&o["value"], 100)
                                && values.insert(o["value"].as_str())
                                && optional(o.get("description"), 100)
                        })
                    {
                        return Err(Problem::Ui(ja!("message.invalid_button")));
                    }
                }
                _ => return Err(Problem::Ui(ja!("message.invalid_button"))),
            }
        }
    }
    Ok(())
}
pub fn validate_modal(v: &Value) -> UiResult<()> {
    if !len(&v["title"], 45) || !len(&v["custom_id"], 100) {
        return Err(Problem::Ui(ja!("form.invalid_definition")));
    }
    let fields = v["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("form.invalid_definition")))?;
    if fields.is_empty() || fields.len() > 5 {
        return Err(Problem::Ui(ja!("form.invalid_field_count")));
    }
    let mut ids = BTreeSet::new();
    for f in fields {
        let c = &f["component"];
        if f["type"] != 18
            || !len(&f["label"], 45)
            || !len(&c["custom_id"], 100)
            || !ids.insert(c["custom_id"].as_str())
        {
            return Err(Problem::Ui(ja!("form.invalid_definition")));
        }
        if c["type"] == 4 {
            if c.get("placeholder").is_some_and(|p| !len(p, 100)) {
                return Err(Problem::Ui(ja!("form.invalid_definition")));
            }
            if c.get("value").is_some_and(|x| {
                x.as_str().is_none_or(|s| {
                    s.encode_utf16().count()
                        > c["max_length"]
                            .as_u64()
                            .and_then(|m| usize::try_from(m).ok())
                            .unwrap_or(4000)
                })
            }) {
                return Err(Problem::Ui(ja!("form.input_too_long")));
            }
        } else if c["type"] == 3 || c["type"] == 22 {
            let options = c["options"]
                .as_array()
                .ok_or(Problem::Ui(ja!("form.invalid_options")))?;
            let max = if c["type"] == 22 { 10 } else { 25 };
            let mut option_ids = BTreeSet::new();
            if options.is_empty() || options.len() > max {
                return Err(Problem::Ui(ja!("form.invalid_option_count")));
            }
            for o in options {
                if !len(&o["label"], 100)
                    || !len(&o["value"], 100)
                    || !option_ids.insert(o["value"].as_str())
                {
                    return Err(Problem::Ui(ja!("form.invalid_options")));
                }
            }
        } else {
            return Err(Problem::Ui(ja!("form.invalid_component")));
        }
    }
    Ok(())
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

pub fn change_kind(ch: &Change) -> &'static str {
    match ch.intent {
        ChangeIntent::Cancel => ja!("change.cancel"),
        ChangeIntent::Correct => ja!("change.correct"),
    }
}
pub fn reason_line(ch: &Change) -> String {
    if ch.reason.text.is_empty() {
        String::new()
    } else {
        ja!("change.reason_line", reason = ch.reason.text)
    }
}
/// `id` の人の名前。訂正後の内容を先に、なければ訂正前の内容から引く。
fn change_name(before: &Preview, after: &Preview, id: &MemberId) -> String {
    let people = before
        .people()
        .into_iter()
        .chain(after.people())
        .map(|p| p.id())
        .collect::<BTreeSet<_>>();
    let name_of = |id: &MemberId| {
        after
            .name_of(id)
            .or_else(|| before.name_of(id))
            .unwrap_or("")
    };
    crate::member_display::name(
        id,
        after
            .name_of(id)
            .or_else(|| before.name_of(id))
            .unwrap_or(id.as_str()),
        people.into_iter().map(|id| (id, name_of(id))),
    )
}
fn delta_summary(ch: &Change, after: &Preview, changed_only: bool) -> String {
    change_delta(&ch.before, after, ch.intent)
        .iter()
        .filter(|(_, v)| !changed_only || !v.is_zero())
        .map(|(id, v)| {
            ja!(
                "change.delta_line",
                delta = grouped_number(&yen(v, true)),
                name = change_name(&ch.before, after, id)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn change_conditions(ch: &Change, after: &Preview) -> UiResult<String> {
    let body = ja!(
        "change.confirmation.body",
        after = match ch.intent {
            ChangeIntent::Cancel => match ch.family() {
                RecordFamily::Adjustment => ja!("adjustment.cancelled").into(),
                RecordFamily::Expense => ja!("change.cancel_after").into(),
            },
            ChangeIntent::Correct => condition_summary(after)?,
        },
        before = condition_summary(&ch.before)?,
        delta = delta_summary(ch, after, false)
    );
    Ok(body)
}
fn with_settled_notice(ch: &Change, body: String) -> String {
    if ch.settled {
        format!("{}\n{}", ja!("settlement.closed_notice"), body)
    } else {
        body
    }
}
pub fn change_summary(ch: &Change, after: &Preview) -> UiResult<String> {
    Ok(with_settled_notice(
        ch,
        ja!(
            "change.confirmation",
            body = change_conditions(ch, after)?,
            id = change_label(ch),
            kind = change_kind(ch),
            reason = reason_line(ch)
        ),
    ))
}
fn change_confirmation_body(ch: &Change, after: &Preview) -> UiResult<String> {
    let reason = if ch.reason.text.is_empty() {
        String::new()
    } else {
        ja!("change.confirmation.reason", reason = ch.reason.text)
    };
    Ok(with_settled_notice(
        ch,
        format!("{reason}{}", change_conditions(ch, after)?),
    ))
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
        &format!("v1:e:preview:{}", c.id().as_str()),
        page,
    );
    validate_message(&v)?;
    Ok(v)
}
pub fn change_post(r: &Receipt, by: roomshare_domain::Actor) -> UiResult<Value> {
    change_post_inner(r, by)
}
fn change_post_inner(r: &Receipt, by: roomshare_domain::Actor) -> UiResult<Value> {
    if r.family() == RecordFamily::Adjustment {
        return adjustment_post(r, by);
    }
    let ch = r.change().ok_or_else(invalid)?;
    let cancel = ch.intent == ChangeIntent::Cancel;
    let render = |detailed: bool| -> UiResult<Value> {
        let delta = delta_summary(ch, &r.preview, true);
        let delta = if delta.is_empty() {
            ja!("change.no_delta").into()
        } else {
            ja!("change.delta_section", people = delta)
        };
        let shares = if !detailed {
            ja!("change.more").into()
        } else if cancel {
            String::new()
        } else {
            changed_shares(ch, &r.preview)
        };
        let changes = if cancel {
            ja!(
                "change.cancelled_terms",
                amount = total(&ch.before)?,
                payer = change_person(ch, &r.preview, &ch.before)?
            )
        } else {
            changed_fields(ch, &r.preview, detailed)?
        };
        let details = if detailed {
            ja!(
                "change.public_sections",
                changes = changes,
                delta = delta,
                reason = reason_line(ch),
                shares = shares
            )
        } else {
            ja!(
                "change.public_compact",
                changes = changes,
                delta = delta,
                reason = reason_line(ch),
                shares = shares
            )
        };
        let body = ja!(
            "change.public",
            actor = actor(by),
            at = seconds(r.at),
            details = with_settled_notice(ch, details)
        );
        let title = ja!(
            "change.public_title",
            kind = if cancel {
                ja!("history.cancel_kind")
            } else {
                ja!("change.correct")
            },
            title = if cancel {
                expense_of(&ch.before)?.0.title()
            } else {
                expense_of(&r.preview)?.0.title()
            }
        );
        let buttons = vec![
            button(
                ja!("expense.detail"),
                &format!("v1:e:detail:{}", r.record().as_str()),
            ),
            button(
                ja!("change.event_detail"),
                &format!("v1:e:event:{}:0", r.confirmation.as_str()),
            ),
        ];
        let v = embed_message(
            &title,
            &body,
            if cancel { COLOR_DANGER } else { COLOR_CONFIRM },
            vec![buttons],
        );
        if detailed || validate_message(&v).is_ok() {
            Ok(v)
        } else {
            pack_change_post(&body, v)
        }
    };
    let detailed = render(true)?;
    let v = if validate_message(&detailed).is_ok() {
        detailed
    } else {
        render(false)?
    };
    validate_message(&v)?;
    Ok(v)
}
/// Grouping 100-digit fractions can exceed the embed budget even after moving
/// allocations to details. Use the content budget too, keeping amount lines whole.
fn pack_change_post(body: &str, mut rendered: Value) -> UiResult<Value> {
    let mut prefix = String::new();
    let mut units = 0;
    for line in body.split_inclusive('\n') {
        let length = line.encode_utf16().count();
        if units + length > 2000 {
            break;
        }
        prefix.push_str(line);
        units += length;
    }
    let rest = body.strip_prefix(prefix.as_str()).unwrap_or_default();
    let suffix = message(rest, vec![]);
    let title = rendered["embeds"][0]["title"].clone();
    let color = rendered["embeds"][0]["color"].clone();
    rendered["content"] = json!(prefix);
    rendered["embeds"] = if suffix["embeds"].as_array().is_some_and(|e| !e.is_empty()) {
        suffix["embeds"].clone()
    } else {
        json!([{"description":rest}])
    };
    rendered["embeds"][0]["title"] = title;
    if let Some(embeds) = rendered["embeds"].as_array_mut() {
        for embed in embeds {
            embed["color"] = color.clone();
        }
    }
    validate_message(&rendered)?;
    Ok(rendered)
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
fn total(p: &Preview) -> UiResult<String> {
    Ok(ja!(
        "amount.yen",
        number = grouped_number(&amount_text(p)),
        sign = ""
    ))
}
fn change_person(ch: &Change, after: &Preview, p: &Preview) -> UiResult<String> {
    let (form, _) = expense_of(p)?;
    Ok(change_name(&ch.before, after, form.terms().payer()))
}
fn allocation_label(p: &Preview, detailed: bool) -> String {
    let expense = match p {
        Preview::Expense { expense, .. } => expense,
        Preview::Adjustment { .. } => return ja!("expense.split.equal").into(),
    };
    let allocation = expense.terms().allocation();
    match allocation.method() {
        SplitMethod::Share(ShareSplit::Ratio) if detailed => ja!(
            "change.ratio",
            values = p
                .people()
                .into_iter()
                .filter_map(|person| allocation
                    .ratio_weights()
                    .and_then(|weights| weights.get(person.id())))
                .map(|weight| weight.decimal_or_fraction())
                .collect::<Vec<_>>()
                .join(":")
        ),
        SplitMethod::Share(ShareSplit::Ratio) => ja!("expense.split.ratio").into(),
        SplitMethod::Amounts => ja!("expense.split.amounts").into(),
        SplitMethod::Share(ShareSplit::Equal) => ja!("expense.split.equal").into(),
    }
}

fn changed_shares(ch: &Change, after: &Preview) -> String {
    let ids = ch
        .before
        .people()
        .into_iter()
        .chain(after.people())
        .map(|p| p.id())
        .collect::<BTreeSet<_>>();
    let mut lines = vec![];
    for id in ids {
        let old = ch.before.share_of(id);
        let new = after.share_of(id);
        if old != new {
            lines.push(ja!(
                "change.share_line",
                after = grouped_number(&yen(&new, false)),
                before = grouped_number(&yen(&old, false)),
                name = change_name(&ch.before, after, id)
            ));
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        ja!("change.shares_section", people = lines.join("\n"))
    }
}
fn changed_fields(ch: &Change, after: &Preview, detailed: bool) -> UiResult<String> {
    let old = &ch.before;
    let (old_form, _) = expense_of(old)?;
    let (new_form, _) = expense_of(after)?;
    let mut lines = vec![];
    if old_form.title() != new_form.title() {
        lines.push(ja!(
            "change.field",
            after = new_form.title(),
            before = old_form.title(),
            label = ja!("expense.field.title")
        ));
    }
    let old_total = total(old)?;
    let new_total = total(after)?;
    if old_total != new_total {
        lines.push(ja!(
            "change.field",
            after = new_total,
            before = old_total,
            label = ja!("change.amount")
        ));
    }
    if old_form.terms().payer() != new_form.terms().payer() {
        lines.push(ja!(
            "change.field",
            after = change_person(ch, after, after)?,
            before = change_person(ch, after, old)?,
            label = ja!("expense.field.payer")
        ));
    }
    if old_form.terms().allocation() != new_form.terms().allocation() {
        let old_label = allocation_label(old, true);
        let new_label = allocation_label(after, true);
        if old_label != new_label {
            lines.push(if detailed {
                ja!(
                    "change.field",
                    after = new_label,
                    before = old_label,
                    label = ja!("expense.field.split")
                )
            } else {
                ja!("change.split_changed").into()
            });
        }
    }
    if old_form.description() != new_form.description() {
        lines.push(ja!("change.description_changed").into());
    }
    Ok(lines.join("\n"))
}
fn condition_summary(p: &Preview) -> UiResult<String> {
    let (form, payer, lines) = match p {
        Preview::Adjustment { .. } => return summary(p),
        Preview::Expense { expense, payer, .. } => (expense, payer, p.expense_lines()?),
    };
    let mut body = ja!(
        "change.conditions",
        amount = total(p)?,
        payer_name = preview_name(p, form.terms().payer(), payer.as_str()),
        title = form.title()
    );
    if !form.description().is_empty() {
        body.push_str(&ja!(
            "expense.description",
            description = form.description()
        ));
    }
    let people = lines
        .iter()
        .map(|l| {
            ja!(
                "change.burden_line",
                amount = grouped_number(&yen(&l.share, false)),
                name = preview_name(p, l.person.id(), l.person.name().as_str()),
                weight = ratio_suffix(form, l.person.id())
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    body.push_str(&ja!("change.shares_section", people = people));
    Ok(body)
}

fn adjustment_modal(s: &FormSession, a: &AdjustmentDraft) -> UiResult<Value> {
    let mut fields = vec![];
    if s.change.is_none() {
        for (field, label_text, selected) in [
            (
                "increase",
                ja!("adjustment.increase"),
                a.form.increase.as_str(),
            ),
            (
                "decrease",
                ja!("adjustment.decrease"),
                a.form.decrease.as_str(),
            ),
        ] {
            let options = candidates(&s.members)
                .map(|m| {
                    option(
                        &member_label(m, &s.members, 100),
                        m.id().as_str(),
                        selected == m.id().as_str(),
                    )
                })
                .collect::<Vec<_>>();
            fields.push(label(
                label_text,
                json!({"type":3,"custom_id":field,"options":options,"min_values":1,"max_values":1}),
            ));
        }
    }
    fields.push(label(
        ja!("expense.field.amount"),
        text("amount", &a.form.amount, 100),
    ));
    let mut reason = text("adjustment_reason", &a.form.reason, 200);
    reason["style"] = json!(2);
    fields.push(label(ja!("adjustment.reason"), reason));
    let v = json!({"custom_id":format!("v1:m:{}",s.id),"title":ja!("adjustment.open"),"components":fields});
    validate_modal(&v)?;
    Ok(v)
}

fn parse_adjustment(s: &FormSession, a: &AdjustmentDraft, data: &Value) -> UiResult<RecordForm> {
    if !wire_fields_valid(data) {
        return Err(Problem::Ui(ja!("form.invalid_structure")));
    }
    let mut expected = BTreeMap::from([("amount", 4), ("adjustment_reason", 4)]);
    if s.change.is_none() {
        expected.extend([("increase", 3), ("decrease", 3)]);
    }
    let mut fields = BTreeMap::new();
    for f in data["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("form.invalid_structure")))?
    {
        let c = &f["component"];
        let id = c["custom_id"]
            .as_str()
            .ok_or(Problem::Ui(ja!("form.invalid_field")))?;
        if expected.get(id).copied() != c["type"].as_i64() || fields.insert(id, c).is_some() {
            return Err(Problem::Ui(ja!("form.invalid_field")));
        }
    }
    if fields.len() != expected.len() {
        return Err(Problem::Ui(ja!("form.missing_fields")));
    }
    let mut a = a.clone();
    a.form.amount = fields["amount"]["value"]
        .as_str()
        .ok_or(Problem::Ui(ja!("form.missing_text")))?
        .trim()
        .into();
    a.form.reason = fields["adjustment_reason"]["value"]
        .as_str()
        .ok_or(Problem::Ui(ja!("form.missing_text")))?
        .trim()
        .into();
    if a.form.amount.chars().count() > 100 || a.form.reason.chars().count() > 200 {
        return Err(Problem::Ui(ja!("form.input_too_long")));
    }
    if s.change.is_none() {
        for (field, target) in [
            ("increase", &mut a.form.increase),
            ("decrease", &mut a.form.decrease),
        ] {
            let values = fields[field]["values"]
                .as_array()
                .ok_or(Problem::Ui(ja!("form.invalid_selection")))?;
            if values.len() != 1 {
                return Err(Problem::Ui(ja!("form.invalid_selection")));
            }
            let id = values[0]
                .as_str()
                .ok_or(Problem::Ui(ja!("form.invalid_selection")))?;
            if !s.members.iter().any(|m| m.id().as_str() == id) {
                return Err(Problem::Ui(ja!("form.selection_not_in_session")));
            }
            *target = id.into();
        }
    }
    Ok(RecordForm::Adjustment(a))
}

/// 残高調整の参照先の表示（E-n・A-n・S-n）。
fn reference_label(r: &Reference) -> String {
    match &r.target {
        ReferenceTarget::Record(family, no) => record_label(*family, *no),
        ReferenceTarget::Settlement(id) => id.as_str().into(),
    }
}

fn adjustment_summary(a: &AdjustmentDraft, members: &[Member]) -> String {
    let shown = members
        .iter()
        .filter(|m| m.id().as_str() == a.form.increase || m.id().as_str() == a.form.decrease)
        .cloned()
        .collect::<Vec<_>>();
    let person = |id: &str| {
        shown
            .iter()
            .find(|m| m.id().as_str() == id)
            .map(|m| member_label(m, &shown, 100))
            .unwrap_or_else(|| id.into())
    };
    let reference = a.reference.as_ref().map(reference_label);
    ja!(
        "adjustment.summary",
        amount = grouped_number(
            &roomshare_domain::PositiveYen::parse_input(&a.form.amount)
                .map(|a| a.as_integer().to_string())
                .unwrap_or_else(|_| a.form.amount.clone())
        ),
        decrease = person(&a.form.decrease),
        increase = person(&a.form.increase),
        reason = a.form.reason,
        reference = reference
            .as_deref()
            .unwrap_or(ja!("adjustment.no_reference"))
    )
}

fn adjustment_post(r: &Receipt, by: roomshare_domain::Actor) -> UiResult<Value> {
    let adjustment = |p: &Preview| match p {
        Preview::Adjustment {
            adjustment,
            reference,
            ..
        } => Ok((
            AdjustmentDraft {
                form: adjustment.to_form(),
                reference: reference.clone(),
            },
            p.adjustment_lines()?,
        )),
        Preview::Expense { .. } => Err(invalid()),
    };
    let details = if let Some(ch) = r.change() {
        let (before, before_lines) = adjustment(&ch.before)?;
        let (after, _) = adjustment(&r.preview)?;
        let changes = match ch.intent {
            ChangeIntent::Cancel => {
                let who = |index: usize| -> UiResult<String> {
                    let p = &before_lines.get(index).ok_or_else(invalid)?.person;
                    Ok(preview_name(&ch.before, p.id(), p.name().as_str()))
                };
                ja!(
                    "adjustment.cancelled_terms",
                    amount = total(&ch.before)?,
                    decrease = who(1)?,
                    increase = who(0)?
                )
            }
            ChangeIntent::Correct => {
                let mut lines = vec![];
                if total(&ch.before)? != total(&r.preview)? {
                    lines.push(ja!(
                        "change.field",
                        after = total(&r.preview)?,
                        before = total(&ch.before)?,
                        label = ja!("change.amount")
                    ));
                }
                if before.form.reason != after.form.reason {
                    lines.push(ja!(
                        "change.field",
                        after = after.form.reason,
                        before = before.form.reason,
                        label = ja!("adjustment.reason")
                    ));
                }
                lines.join("\n")
            }
        };
        let delta = delta_summary(ch, &r.preview, false);
        ja!(
            "change.public_sections",
            changes = changes,
            delta = ja!("change.delta_section", people = delta),
            reason = reason_line(ch),
            shares = ""
        )
    } else {
        summary(&r.preview)?
    };
    let (title, color) = match r.change().map(|ch| ch.intent) {
        Some(ChangeIntent::Cancel) => (ja!("adjustment.cancel_title").into(), COLOR_DANGER),
        Some(ChangeIntent::Correct) => (ja!("adjustment.correct_title").into(), COLOR_CONFIRM),
        None => (
            ja!(
                "record.detail_title",
                amount = grouped_number(&amount_text(&r.preview)),
                title = ja!("adjustment.open")
            ),
            COLOR_ACCOUNTING,
        ),
    };
    let details = if let Some(ch) = r.change() {
        with_settled_notice(ch, details)
    } else {
        details
    };
    let v = embed_message(
        &title,
        &ja!(
            "adjustment.public",
            actor = actor(by),
            at = seconds(r.at),
            details = details
        ),
        color,
        vec![vec![button(
            ja!("expense.detail"),
            &format!("v1:e:detail:{}", r.record().as_str()),
        )]],
    );
    validate_message(&v)?;
    Ok(v)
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

pub mod route;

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
