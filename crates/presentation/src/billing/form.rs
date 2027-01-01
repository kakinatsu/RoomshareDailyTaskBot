//! 定期支払いの入力の準備とフォーム、届いた値の読み取り。
use super::route::BillingRoute;
use super::schedule::{format_jst_date, period};
use super::terms::kind_label;
use crate::amount::grouped_number;
use crate::discord::route::{MenuRoute, RouteInput};
use crate::discord::{button, message_rows, primary_button, validation};
use crate::error::{Problem, UiResult};
use crate::record;
use roomshare_application::billing::*;
use roomshare_application::record::RecordForm;
use roomshare_dialogue::billing::{BillingSession, BillingStage};
use roomshare_dialogue::record::{Definition, FormSession, Stage};
use serde_json::{json, Value};

pub fn choose_kind() -> Value {
    message_rows(
        ja!("billing.choose_kind"),
        vec![
            vec![
                primary_button(
                    ja!("billing.fixed"),
                    &BillingRoute::Kind(BillingKind::Fixed).custom_id(),
                ),
                primary_button(
                    ja!("billing.variable"),
                    &BillingRoute::Kind(BillingKind::Variable).custom_id(),
                ),
            ],
            vec![button(
                ja!("menu.back_to_account"),
                &MenuRoute::Account.custom_id(),
            )],
        ],
    )
}

fn ready_schedule_summary(input: &BillingInput) -> String {
    let title = input.expense.title.replace(['\r', '\n'], " ");
    if title.is_empty() {
        return String::new();
    }
    if let Ok(schedule) = input.schedule() {
        if let Ok(first) = schedule.occurrence(schedule.first_month) {
            let first_period = period(first.month, first.last_month);
            let date = format_jst_date(schedule.first_run.jst_date());
            return match input.kind {
                BillingKind::Fixed => ja!(
                    "billing.ready.summary_fixed",
                    amount = grouped_number(&input.expense.amount),
                    date = date,
                    interval = schedule.interval.get(),
                    period = first_period,
                    title = title
                ),
                BillingKind::Variable => ja!(
                    "billing.ready.summary_variable",
                    date = date,
                    interval = schedule.interval.get(),
                    period = first_period,
                    title = title
                ),
            };
        }
    }
    ready_title_summary(input)
}

fn ready_title_summary(input: &BillingInput) -> String {
    let title = input.expense.title.replace(['\r', '\n'], " ");
    if title.is_empty() {
        return String::new();
    }
    match input.kind {
        BillingKind::Fixed if !input.expense.amount.is_empty() => ja!(
            "billing.ready.title_fixed",
            amount = grouped_number(&input.expense.amount),
            title = title
        ),
        BillingKind::Variable => ja!("billing.ready.title_variable", title = title),
        BillingKind::Fixed => ja!("billing.ready.title_plain", title = title),
    }
}

pub fn ready(s: &BillingSession) -> Value {
    let kind = kind_label(s.input.kind);
    let (content, open_label, back_button) = match s.stage {
        BillingStage::Schedule | BillingStage::Confirm | BillingStage::EndConfirm(..) => (
            match s.input.kind {
                BillingKind::Fixed => ja!("billing.ready.schedule_fixed").into(),
                BillingKind::Variable => ja!("billing.ready.schedule_variable").into(),
            },
            ja!("billing.open_schedule"),
            button(ja!("menu.back_to_account"), &MenuRoute::Account.custom_id()),
        ),
        BillingStage::People => (
            ja!(
                "billing.ready.people",
                kind = kind,
                summary = ready_schedule_summary(&s.input)
            ),
            ja!("billing.open_people"),
            button(ja!("menu.back_to_account"), &MenuRoute::Account.custom_id()),
        ),
        BillingStage::Ratio => (
            ja!(
                "billing.ready.ratio",
                kind = kind,
                summary = ready_title_summary(&s.input)
            ),
            ja!("expense.ratio_input"),
            button(ja!("menu.back_to_account"), &MenuRoute::Account.custom_id()),
        ),
        BillingStage::Amounts => (
            ja!(
                "billing.ready.amounts",
                kind = kind,
                summary = ready_title_summary(&s.input)
            ),
            ja!("expense.amounts_input"),
            button(ja!("menu.back_to_account"), &MenuRoute::Account.custom_id()),
        ),
        BillingStage::End(no) => {
            let title = s.input.expense.title.replace(['\r', '\n'], " ");
            let summary = if title.is_empty() {
                String::new()
            } else {
                ja!("billing.ready.title_plain", title = title)
            };
            (
                ja!("billing.ready.end", summary = summary),
                ja!("billing.open_end"),
                button(
                    ja!("change.back_detail"),
                    &BillingRoute::Detail(no, None).custom_id(),
                ),
            )
        }
    };
    message_rows(
        &content,
        vec![
            vec![primary_button(
                open_label,
                &BillingRoute::Open(RouteInput::Valid(s.id.clone())).custom_id(),
            )],
            vec![back_button],
        ],
    )
}

pub fn shared_session(s: &BillingSession) -> FormSession {
    FormSession {
        id: s.id.clone(),
        guild: s.guild,
        actor: s.actor,
        channel: s.channel,
        expires: s.expires,
        guard: s.guard.clone(),
        members: s.members.clone(),
        input: RecordForm::Expense(s.input.expense.clone()),
        definition: Definition::V2,
        stage: match s.stage {
            BillingStage::Ratio => Stage::Ratio,
            BillingStage::Amounts => Stage::Amounts,
            BillingStage::Schedule
            | BillingStage::People
            | BillingStage::Confirm
            | BillingStage::End(_)
            | BillingStage::EndConfirm(..) => Stage::Basic,
        },
        allowed_splits: s.input.kind.allowed_splits(),
        change: None,
    }
}

fn field(label: &str, id: &str, value: &str, max: usize, placeholder: Option<&str>) -> Value {
    let mut c = json!({"type":4,"custom_id":id,"style":1,"required":true,"max_length":max});
    if let Some(placeholder) = placeholder {
        c["placeholder"] = json!(placeholder);
    }
    if !value.is_empty() {
        c["value"] = json!(value);
    }
    json!({"type":18,"label":label,"component":c})
}

pub fn modal(s: &BillingSession) -> UiResult<Value> {
    let mut fields = match s.stage {
        BillingStage::Schedule => vec![
            field(
                ja!("expense.field.title"),
                "title",
                &s.input.expense.title,
                100,
                None,
            ),
            field(
                ja!("expense.field.amount"),
                "amount",
                &s.input.expense.amount,
                100,
                Some(ja!("billing.amount_example")),
            ),
            field(
                ja!("billing.interval_field"),
                "interval",
                &s.input.interval,
                2,
                Some(ja!("billing.interval_example")),
            ),
            field(
                ja!("billing.month_field"),
                "first_month",
                &s.input.first_month,
                7,
                Some(ja!("billing.month_example")),
            ),
            field(
                ja!("billing.date_field"),
                "first_run",
                &s.input.first_run,
                10,
                Some(ja!("billing.date_example")),
            ),
        ],
        BillingStage::End(_) => vec![field(
            ja!("billing.last_month_field"),
            "last_month",
            &s.input.first_month,
            7,
            Some(ja!("billing.month_example")),
        )],
        BillingStage::People | BillingStage::Ratio | BillingStage::Amounts => {
            let mut modal = record::modal(&shared_session(s))?;
            if s.input.kind == BillingKind::Variable && s.stage == BillingStage::People {
                modal["components"] = json!(modal["components"]
                    .as_array()
                    .ok_or(Problem::Ui(ja!("form.invalid_field")))?
                    .iter()
                    .skip(2)
                    .cloned()
                    .collect::<Vec<_>>());
            }
            modal["custom_id"] =
                json!(BillingRoute::Submit(RouteInput::Valid(s.id.clone())).custom_id());
            if s.stage == BillingStage::People {
                modal["title"] = json!(ja!("billing.modal.people"));
            }
            return Ok(modal);
        }
        BillingStage::Confirm | BillingStage::EndConfirm(..) => {
            return Err(Problem::Ui(ja!("confirmation.mismatch")))
        }
    };
    if s.input.kind == BillingKind::Variable && s.stage == BillingStage::Schedule {
        fields.remove(1);
    }
    let modal_title = match s.stage {
        BillingStage::End(_) => ja!("billing.modal.end"),
        BillingStage::Schedule
        | BillingStage::People
        | BillingStage::Ratio
        | BillingStage::Amounts
        | BillingStage::Confirm
        | BillingStage::EndConfirm(..) => ja!("billing.modal.schedule"),
    };
    let v = json!({"custom_id":BillingRoute::Submit(RouteInput::Valid(s.id.clone())).custom_id(),"title":modal_title,"components":fields});
    validation::validate_modal(&v)?;
    Ok(v)
}

pub fn texts(data: &Value, expected: &[&str]) -> UiResult<Vec<String>> {
    if !validation::wire_fields_valid(data) {
        return Err(Problem::Ui(ja!("form.invalid_field")));
    }
    let fields = data["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("form.invalid_field")))?;
    if fields.len() != expected.len() {
        return Err(Problem::Ui(ja!("form.invalid_field")));
    }
    expected
        .iter()
        .map(|id| {
            fields
                .iter()
                .find(|f| f["component"]["custom_id"] == *id && f["component"]["type"] == 4)
                .and_then(|f| f["component"]["value"].as_str())
                .map(str::to_owned)
                .ok_or(Problem::Ui(ja!("form.invalid_field")))
        })
        .collect()
}

pub fn parse_people(s: &BillingSession, data: &Value) -> UiResult<RecordForm> {
    let mut data = data.clone();
    if s.input.kind == BillingKind::Variable && s.stage == BillingStage::People {
        let fields = data["components"]
            .as_array_mut()
            .ok_or(Problem::Ui(ja!("form.invalid_field")))?;
        // 共通の選択検証へ、画面では変更させない件名・空の金額を渡す。
        fields.insert(
            0,
            json!({"type":18,"component":{"type":4,"custom_id":"amount","value":""}}),
        );
        fields.insert(0,json!({"type":18,"component":{"type":4,"custom_id":"title","value":s.input.expense.title}}));
    }
    record::parse(&shared_session(s), &data)
}

pub fn amount_modal(s: &FormSession) -> UiResult<Value> {
    let value = match &s.input {
        RecordForm::Recurring(_, f) => &f.amount,
        RecordForm::Expense(_) | RecordForm::Adjustment(_) => {
            return Err(Problem::Ui(ja!("confirmation.mismatch")))
        }
    };
    let v = json!({"custom_id":BillingRoute::AmountSubmit(RouteInput::Valid(s.id.clone())).custom_id(),"title":ja!("billing.register_amount"),"components":[field(ja!("expense.field.amount"),"amount",value,100,Some(ja!("billing.amount_example")))]});
    validation::validate_modal(&v)?;
    Ok(v)
}
