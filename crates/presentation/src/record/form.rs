//! 立替・残高調整のフォームと、フォームから届いた値の厳密な読み取り。
use super::expense_form;
use super::route::submit_id;
use super::summary::short_date;
use crate::discord::validation::{validate_modal, wire_fields_valid};
use crate::error::{Problem, UiResult};
use crate::member_display::label as member_label;
use roomshare_application::record::{AdjustmentDraft, Member, RecordForm};
use roomshare_dialogue::record::{FormSession, Stage};
use roomshare_domain::expense::{ExpenseDate, ExpenseForm, ShareSplit, SplitMethod};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 立替日の欄に打てる文字数。
const EXPENSE_DATE_MAX: usize = 20;

/// 理由の欄の本文（前後の空白を除く）。欄がなければ `None`。
pub fn reason_text(data: &Value) -> Option<String> {
    data["components"][0]["component"]["value"]
        .as_str()
        .map(|v| v.trim().to_string())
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
        Stage::Basic | Stage::Conditions | Stage::Ratio | Stage::Amounts | Stage::Replace => None,
    };
    if let Some((id, value, max, label_text, title)) = text_stage {
        let mut c = text(id, value, max);
        c["style"] = json!(2);
        c["required"] = json!(s.stage == Stage::CancelOther);
        let mut components = vec![label(label_text, c)];
        if s.stage == Stage::Details && s.selects_expense_date() {
            let typed = expense_form(input).map_or("", |f| f.expense_date.as_str());
            let shown = ExpenseDate::parse(typed).map(short_date);
            let mut date = text(
                "expense_date",
                shown.as_deref().unwrap_or(typed),
                EXPENSE_DATE_MAX,
            );
            date["placeholder"] = json!(ja!("expense.date_example"));
            components.insert(0, label(ja!("expense.date"), date));
        }
        let v = json!({"custom_id":submit_id(&s.id),"title":title,"components":components});
        validate_modal(&v)?;
        return Ok(v);
    }
    let form = match input {
        RecordForm::Adjustment(a) if s.stage == Stage::Basic => return adjustment_modal(s, a),
        RecordForm::Adjustment(_) => return Err(Problem::Ui(ja!("form.invalid_numbers_stage"))),
        RecordForm::Expense(f) | RecordForm::Recurring(_, f) => f,
    };
    if !matches!(s.stage, Stage::Basic | Stage::Conditions) {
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
        let form = json!({"custom_id":submit_id(&s.id),"title":if ratio {ja!("expense.ratio_input")}else{ja!("expense.amounts_input")},"components":fields});
        validate_modal(&form)?;
        return Ok(form);
    }
    let amount = label(
        ja!("expense.field.amount"),
        text("amount", &form.amount, 100),
    );
    if s.stage == Stage::Basic && input.recurring().is_some() {
        let v = json!({"custom_id":submit_id(&s.id),"title":ja!("billing.register_amount"),"components":[amount]});
        validate_modal(&v)?;
        return Ok(v);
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
    let title = label(ja!("expense.field.title"), text("title", &form.title, 100));
    let (form_title, mut components) = if s.stage == Stage::Conditions {
        (ja!("expense.edit_conditions"), vec![title])
    } else {
        (ja!("expense.form_title"), vec![title, amount])
    };
    components.extend([
        label(ja!("expense.field.payer"),json!({"type":3,"custom_id":"payer","options":payer,"min_values":1,"max_values":1})),
        label(ja!("expense.field.participants"),json!({"type":22,"custom_id":"participants","options":people,"required":false,"min_values":0,"max_values":s.members.len()})),
        label(ja!("expense.field.split"),json!({"type":3,"custom_id":"split","options":splits,"min_values":1,"max_values":1}))
    ]);
    let form = json!({"custom_id":submit_id(&s.id),"title":form_title,"components":components});
    validate_modal(&form)?;
    Ok(form)
}

/// フォームから届いた値を、入力にする。値の形だけを確かめる（規則は確認を出すときに確かめる）。
pub fn parse(s: &FormSession, data: &Value) -> UiResult<RecordForm> {
    let form = match &s.input {
        RecordForm::Adjustment(a) => {
            return match s.stage {
                Stage::Basic => parse_adjustment(s, a, data),
                Stage::Details => Err(Problem::Ui(ja!("form.invalid_field"))),
                Stage::Conditions
                | Stage::Ratio
                | Stage::Amounts
                | Stage::Reason
                | Stage::CancelOther
                | Stage::Replace => {
                    // 残高調整には立替の項目がない。理由と数の段は、送られた値を形だけ確かめて読まない。
                    let expected = match s.stage {
                        Stage::Reason | Stage::CancelOther => [("reason".into(), 4)].into(),
                        Stage::Basic
                        | Stage::Conditions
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
    let amount_only = s.stage == Stage::Basic && s.input.recurring().is_some();
    let expected: BTreeMap<String, i64> = if s.stage == Stage::Details {
        std::iter::once("description")
            .chain(s.selects_expense_date().then_some("expense_date"))
            .map(|id| (id.into(), 4))
            .collect()
    } else if text_stage {
        [("reason".into(), 4)].into()
    } else if amount_only {
        [("amount".into(), 4)].into()
    } else if matches!(s.stage, Stage::Basic | Stage::Conditions) {
        [
            Some(("title", 4)),
            (s.stage == Stage::Basic).then_some(("amount", 4)),
            Some(("payer", 3)),
            Some(("participants", 22)),
            Some(("split", 3)),
        ]
        .into_iter()
        .flatten()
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
            if s.selects_expense_date() {
                input.expense_date = value("expense_date")?;
            }
            if input.description.chars().count() > 1000
                || input.expense_date.chars().count() > EXPENSE_DATE_MAX
            {
                return Err(Problem::Ui(ja!("form.input_too_long")));
            }
        }
        return Ok(s.input.with_expense(input));
    }
    if !matches!(s.stage, Stage::Basic | Stage::Conditions) {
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
    if amount_only {
        let amount = value("amount")?;
        if amount.chars().count() > 100 {
            return Err(Problem::Ui(ja!("form.input_too_long")));
        }
        return Ok(s.input.with_expense(ExpenseForm {
            amount,
            ..form.clone()
        }));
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
    let amount = if s.stage == Stage::Conditions {
        form.amount.clone()
    } else {
        value("amount")?
    };
    if title.chars().count() > 100 || amount.chars().count() > 100 {
        return Err(Problem::Ui(ja!("form.input_too_long")));
    }
    Ok(s.input.with_expense(ExpenseForm {
        description: form.description.clone(),
        expense_date: form.expense_date.clone(),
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
    let v =
        json!({"custom_id":submit_id(&s.id),"title":ja!("adjustment.open"),"components":fields});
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
