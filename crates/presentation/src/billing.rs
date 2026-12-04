use crate::discord::{
    danger_button, embed_message, message_rows, primary_button, select_menu, select_option,
    success_button, COLOR_ACCOUNTING, COLOR_CONFIRM, COLOR_DANGER, COLOR_MUTED, COLOR_SUCCESS,
};
use crate::error::{Problem, UiResult};
use crate::record::{self, button};
use roomshare_application::billing::flow::{BillingScreen, OccurrenceBlock, SkipSource};
use roomshare_application::billing::*;
use roomshare_application::record::{Definition, FormSession, RecordForm, Stage};
use roomshare_domain::billing::*;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use serde_json::{json, Value};

pub fn unavailable() -> Problem {
    Problem::Ui(ja!("draft.unavailable"))
}

pub fn occurrence_label(o: BillingOccurrence) -> UiResult<String> {
    let period = occurrence_period(o)?;
    Ok(ja!("billing.occurrence", period = period, rule = o.rule))
}
pub fn occurrence_period(o: BillingOccurrence) -> UiResult<String> {
    let last = o
        .month
        .advance(o.interval.get().saturating_sub(1))
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(period(o.month, last))
}
fn period(first: BillingMonth, last: BillingMonth) -> String {
    if first == last {
        ja!("billing.month", month = first.month(), year = first.year())
    } else if first.year() == last.year() {
        ja!(
            "billing.months",
            last = last.month(),
            month = first.month(),
            year = first.year()
        )
    } else {
        ja!(
            "billing.months_year",
            last = last.month(),
            last_year = last.year(),
            month = first.month(),
            year = first.year()
        )
    }
}
fn weekday_label(day: roomshare_domain::time::Weekday) -> &'static str {
    match day {
        roomshare_domain::time::Weekday::Mon => ja!("date.weekday.mon"),
        roomshare_domain::time::Weekday::Tue => ja!("date.weekday.tue"),
        roomshare_domain::time::Weekday::Wed => ja!("date.weekday.wed"),
        roomshare_domain::time::Weekday::Thu => ja!("date.weekday.thu"),
        roomshare_domain::time::Weekday::Fri => ja!("date.weekday.fri"),
        roomshare_domain::time::Weekday::Sat => ja!("date.weekday.sat"),
        roomshare_domain::time::Weekday::Sun => ja!("date.weekday.sun"),
    }
}
fn format_jst_date(date: roomshare_domain::time::JstDate) -> String {
    ja!(
        "date.jst_date",
        day = format!("{:02}", date.day),
        month = format!("{:02}", date.month),
        weekday = weekday_label(date.weekday),
        year = format!("{:04}", date.year)
    )
}
fn format_jst_datetime(at: roomshare_domain::time::Timestamp) -> UiResult<String> {
    let dt = at
        .jst_datetime()
        .ok_or(Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(ja!(
        "date.jst_datetime",
        date = format_jst_date(dt.date),
        hour = format!("{:02}", dt.hour),
        minute = format!("{:02}", dt.minute)
    ))
}
fn format_run_date(at: roomshare_domain::time::Timestamp) -> UiResult<String> {
    let dt = at
        .jst_datetime()
        .ok_or(Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(format_jst_date(dt.date))
}
fn plan(p: ScheduledOccurrence) -> UiResult<String> {
    Ok(ja!(
        "billing.plan",
        datetime = format_jst_datetime(p.at)?,
        period = period(p.month, p.last_month)
    ))
}
pub fn choose_kind() -> Value {
    message_rows(
        ja!("billing.choose_kind"),
        vec![
            vec![
                primary_button(ja!("billing.fixed"), "v1:b:fixed"),
                primary_button(ja!("billing.variable"), "v1:b:variable"),
            ],
            vec![button(ja!("menu.back_to_account"), "v1:n:account")],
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
                    amount = record::grouped_number(&input.expense.amount),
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
            amount = record::grouped_number(&input.expense.amount),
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
            button(ja!("menu.back_to_account"), "v1:n:account"),
        ),
        BillingStage::People => (
            ja!(
                "billing.ready.people",
                kind = kind,
                summary = ready_schedule_summary(&s.input)
            ),
            ja!("billing.open_people"),
            button(ja!("menu.back_to_account"), "v1:n:account"),
        ),
        BillingStage::Ratio => (
            ja!(
                "billing.ready.ratio",
                kind = kind,
                summary = ready_title_summary(&s.input)
            ),
            ja!("expense.ratio_input"),
            button(ja!("menu.back_to_account"), "v1:n:account"),
        ),
        BillingStage::Amounts => (
            ja!(
                "billing.ready.amounts",
                kind = kind,
                summary = ready_title_summary(&s.input)
            ),
            ja!("expense.amounts_input"),
            button(ja!("menu.back_to_account"), "v1:n:account"),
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
                    &format!("v1:b:detail:{}", no.get()),
                ),
            )
        }
    };
    message_rows(
        &content,
        vec![
            vec![primary_button(open_label, &format!("v1:b:o:{}", s.id))],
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
            modal["custom_id"] = json!(format!("v1:b:m:{}", s.id));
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
    let v = json!({"custom_id":format!("v1:b:m:{}",s.id),"title":modal_title,"components":fields});
    record::validate_modal(&v)?;
    Ok(v)
}
pub fn texts(data: &Value, expected: &[&str]) -> UiResult<Vec<String>> {
    if !record::wire_fields_valid(data) {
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
pub fn confirmation(s: &BillingSession, now: roomshare_domain::time::Timestamp) -> UiResult<Value> {
    confirmation_page(s, now, 0)
}
pub fn confirmation_page(
    s: &BillingSession,
    now: roomshare_domain::time::Timestamp,
    page: usize,
) -> UiResult<Value> {
    let terms = s.input.validate(&s.members)?;
    let schedule = terms.schedule();
    let plans = terms
        .plans(3)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let mut sections = vec![terms_summary(&terms)?];
    let mut plan_lines = vec![ja!(
        "billing.plan_header",
        interval = schedule.interval.get(),
        kind = kind_label(terms.kind())
    )];
    for p in plans {
        plan_lines.push(ja!(
            "billing.plan_item",
            date = format_run_date(p.at)?,
            period = period(p.month, p.last_month)
        ));
    }
    sections.push(plan_lines.join("\n"));
    if schedule
        .first_run
        .is_previous_month(now)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?
    {
        sections.push(ja!(
            "billing.past_warning",
            action = match s.input.kind {
                BillingKind::Fixed => ja!("billing.automatic_action"),
                BillingKind::Variable => ja!("billing.request_action"),
            }
        ));
    }
    sections.push(ja!("billing.overlap").into());
    let v = record::paged_embed_message(
        ja!("billing.confirm_title"),
        &sections.join("\n\n"),
        COLOR_CONFIRM,
        vec![
            vec![success_button(
                ja!("billing.create"),
                &format!("v1:b:create:{}", s.id),
            )],
            vec![
                button(
                    ja!("billing.edit_schedule"),
                    &format!("v1:b:schedule:{}", s.id),
                ),
                button(ja!("expense.edit"), &format!("v1:b:people:{}", s.id)),
            ],
            vec![danger_button(
                ja!("draft.discard"),
                &format!("v1:b:discard:{}", s.id),
            )],
        ],
        &format!("v1:b:previewtext:{}", s.id),
        page,
    );
    record::validate_message(&v)?;
    Ok(v)
}
fn option(label: &str, value: &str, description: &str) -> Value {
    // 選択肢内ではDiscordのメンション・日時構文を展開できない。
    select_option(
        &label.replace('<', "＜").replace('>', "＞"),
        value,
        &description.replace('<', "＜").replace('>', "＞"),
    )
}
fn schedule_summary(terms: &BillingTerms) -> UiResult<String> {
    let schedule = terms.schedule();
    let first = schedule
        .occurrence(schedule.first_month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    Ok(ja!(
        "billing.schedule",
        datetime = format_jst_datetime(first.at)?,
        interval = schedule.interval.get(),
        kind = kind_label(terms.kind()),
        period = period(first.month, first.last_month)
    ))
}
fn checked(v: Value) -> UiResult<Value> {
    record::validate_message(&v)?;
    Ok(v)
}
/// ページ送りで本文が分かれても、表示中のページ末尾に照合用IDを残す。
fn with_rule_id(mut v: Value, no: BillingRuleNo) -> UiResult<Value> {
    if let Some(embeds) = v["embeds"].as_array_mut() {
        if let Some(last) = embeds.last_mut() {
            let text = format!(
                "{}\n-# ID: {no}",
                last["description"].as_str().unwrap_or("")
            );
            let color = last["color"].clone();
            let mut parts = crate::discord::text_parts(&text, 4096).into_iter();
            last["description"] = json!(parts.next().unwrap_or_default());
            embeds.extend(parts.map(|part| json!({"description":part,"color":color})));
        }
    }
    checked(v)
}
fn paged_title(title: &str, total: usize, size: usize, page: usize) -> String {
    if total == 0 {
        title.into()
    } else {
        ja!(
            "billing.paged_title",
            count = total.div_ceil(size),
            page = page + 1,
            title = title
        )
    }
}
pub fn list(rules: &[(BillingRule, Option<ScheduledOccurrence>)], page: usize) -> UiResult<Value> {
    let page = page.min(rules.len().saturating_sub(1) / 10);
    let mut lines = vec![];
    let mut options = vec![];
    for (rule, next) in rules.iter().skip(page * 10).take(10) {
        let form = rule.terms.form();
        let item_title = form.title.replace(['\r', '\n'], " ");
        let title = if rule.ending.is_some() {
            ja!("billing.ended_title", title = item_title)
        } else {
            item_title.clone()
        };
        let label = if rule.ending.is_some() {
            let suffix_units = ja!("billing.ended_title", title = "")
                .encode_utf16()
                .count();
            ja!(
                "billing.ended_title",
                title =
                    crate::discord::shortened(&item_title, 100_usize.saturating_sub(suffix_units))
            )
        } else {
            item_title
        };
        let amount = match rule.terms.kind() {
            BillingKind::Fixed => ja!(
                "billing.fixed_amount",
                amount = record::grouped_number(&form.amount)
            ),
            BillingKind::Variable => ja!("billing.variable_amount").into(),
        };
        let next_text = match next {
            Some(p) => plan(*p)?,
            None => ja!("billing.no_next").into(),
        };
        lines.push(ja!(
            "billing.list_item",
            amount = amount,
            next = next_text,
            title = title
        ));
        let description = match rule.terms.kind() {
            BillingKind::Fixed => ja!("billing.fixed_option", amount = amount),
            BillingKind::Variable => ja!(
                "billing.variable_option",
                interval = rule.terms.schedule().interval.get()
            ),
        };
        options.push(option(
            &label,
            &format!("v1:b:detail:{}", rule.no.get()),
            &description,
        ));
    }
    if rules.is_empty() {
        lines.push(ja!("billing.empty").into());
    }
    let mut navigation = vec![];
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &format!("v1:b:list:{}", page - 1),
        ));
    }
    if (page + 1) * 10 < rules.len() {
        navigation.push(button(
            ja!("change.next"),
            &format!("v1:b:list:{}", page + 1),
        ));
    }
    navigation.push(button(ja!("menu.back_to_account"), "v1:n:account"));
    let selection = if options.is_empty() {
        vec![]
    } else {
        vec![select_menu(
            "v1:b:list:pick",
            ja!("billing.list_placeholder"),
            options,
        )]
    };
    checked(embed_message(
        &paged_title(ja!("billing.list_title"), rules.len(), 10, page),
        &lines.join("\n"),
        COLOR_ACCOUNTING,
        vec![
            selection,
            vec![primary_button(ja!("billing.new"), "v1:b:new")],
            navigation,
        ],
    ))
}

pub fn detail(
    rule: &BillingRule,
    next: Option<ScheduledOccurrence>,
    recent: &[(
        BillingMonth,
        roomshare_application::record::Receipt,
        OccurrenceState,
    )],
    waiting: &[(BillingMonth, OccurrenceState)],
    delivery: roomshare_application::record::Delivery,
    page: usize,
) -> UiResult<Value> {
    let title = if rule.ending.is_some() {
        ja!("billing.ended_title", title = rule.terms.form().title)
    } else {
        rule.terms.form().title
    };
    let mut sections = vec![match rule.terms.kind() {
        BillingKind::Fixed => format!(
            "{}\n{}",
            ja!(
                "billing.fixed_amount_line",
                amount = record::grouped_number(&rule.terms.form().amount)
            ),
            terms_details(&rule.terms)?
        ),
        BillingKind::Variable => terms_details(&rule.terms)?,
    }];
    let next_text = match next {
        Some(p) => plan(p)?,
        None => ja!("billing.no_next").into(),
    };
    sections.push(format!(
        "{}\n{}",
        schedule_summary(&rule.terms)?,
        ja!("billing.next_line", next = next_text)
    ));
    let mut history_lines = vec![];
    let mut options = vec![];
    let mut selected = std::collections::BTreeSet::new();
    for (month, state) in waiting
        .iter()
        .rev()
        .filter(|(_, s)| *s == OccurrenceState::Pending)
        .take(5)
    {
        let o = rule
            .occurrence(*month)
            .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
        let period = occurrence_period(o)?;
        let value = format!("v1:b:occurrence:{}:{month}", rule.no.get());
        if selected.insert(value.clone()) {
            history_lines.push(ja!(
                "billing.occurrence_item",
                period = period,
                state = state_text(*state)
            ));
            options.push(option(
                &ja!("billing.waiting_option", period = period),
                &value,
                ja!("billing.waiting_description"),
            ));
        }
    }
    for (month, receipt, state) in recent.iter().rev().take(10) {
        let o = rule
            .occurrence(*month)
            .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
        let period = occurrence_period(o)?;
        let amount = match &receipt.preview {
            roomshare_application::record::Preview::Expense { expense, .. } => {
                record::grouped_number(&expense.terms().amount().as_integer().to_string())
            }
            roomshare_application::record::Preview::Adjustment { .. } => String::new(),
        };
        let value = format!("v1:e:detail:{}", receipt.record().as_str());
        if selected.insert(value.clone()) {
            history_lines.push(ja!(
                "billing.recent",
                amount = amount,
                period = period,
                state = state_text(*state)
            ));
            options.push(option(
                &ja!("billing.recent_option", amount = amount, period = period),
                &value,
                state_text(*state),
            ));
        }
    }
    if !history_lines.is_empty() {
        sections.push(history_lines.join("\n"));
    }
    let selection = if options.is_empty() {
        vec![]
    } else {
        vec![select_menu(
            "v1:b:detail:pick",
            ja!("billing.detail_placeholder"),
            options,
        )]
    };
    let primary = if rule.terms.kind() == BillingKind::Variable {
        vec![primary_button(
            ja!("billing.occurrences"),
            &format!("v1:b:occurrences:{}:0", rule.no.get()),
        )]
    } else {
        vec![]
    };
    let mut status_lines = vec![];
    let destructive = if let Some(last) = rule.ending {
        status_lines.push(ja!("billing.ending", month = last));
        vec![]
    } else {
        vec![danger_button(
            ja!("billing.end"),
            &format!("v1:b:end:{}", rule.no.get()),
        )]
    };
    status_lines.push(record::delivery_text(delivery).into());
    sections.push(status_lines.join("\n"));
    with_rule_id(
        record::paged_embed_message(
            &title,
            &sections.join("\n\n"),
            if rule.ending.is_some() {
                COLOR_MUTED
            } else {
                COLOR_ACCOUNTING
            },
            vec![
                selection,
                primary,
                destructive,
                vec![button(ja!("billing.back"), "v1:b:list:0")],
            ],
            &format!("v1:b:detailtext:{}", rule.no.get()),
            page,
        ),
        rule.no,
    )
}

pub fn end_confirmation(
    s: &BillingSession,
    after: &[BillingMonth],
    page: usize,
) -> UiResult<Value> {
    let BillingStage::EndConfirm(rule, last) = s.stage else {
        return Err(Problem::Ui(ja!("confirmation.mismatch")));
    };
    with_rule_id(
        record::paged_embed_message(
            ja!("billing.end_title"),
            &ja!(
                "billing.end_confirmation",
                count = after.len(),
                last = last,
                months = if after.is_empty() {
                    String::new()
                } else {
                    ja!(
                        "billing.after_months",
                        months = after
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("、")
                    )
                }
            ),
            COLOR_DANGER,
            vec![
                vec![danger_button(
                    ja!("billing.confirm_end"),
                    &format!("v1:b:end_confirm:{}", s.id),
                )],
                vec![button(
                    ja!("billing.back"),
                    &format!("v1:b:detail:{}", rule.get()),
                )],
            ],
            &format!("v1:b:endtext:{}", s.id),
            page,
        ),
        rule,
    )
}

fn kind_label(kind: BillingKind) -> &'static str {
    match kind {
        BillingKind::Fixed => ja!("billing.fixed_kind"),
        BillingKind::Variable => ja!("billing.variable_kind"),
    }
}
fn variable_person_name(people: &[roomshare_application::record::Person], id: &str) -> String {
    people
        .iter()
        .find(|p| p.id().as_str() == id)
        .map(|p| {
            crate::member_display::name(
                p.id(),
                p.name().as_str(),
                people.iter().map(|p| (p.id(), p.name().as_str())),
            )
        })
        .unwrap_or_else(|| id.to_owned())
}
fn terms_details(terms: &BillingTerms) -> UiResult<String> {
    Ok(match terms {
        BillingTerms::Fixed(t) => record::summary_details(&t.preview())?,
        BillingTerms::Variable(t) => {
            let form = t.form();
            let people = t.people();
            let lines = form
                .participants
                .iter()
                .map(|id| {
                    let allocation = match form.split {
                        Some(SplitMethod::Share(ShareSplit::Equal)) | None => {
                            ja!("expense.split.equal").into()
                        }
                        Some(SplitMethod::Share(ShareSplit::Ratio)) => ja!(
                            "billing.variable_ratio",
                            weight = form.ratios.get(id).cloned().unwrap_or_default()
                        ),
                        Some(SplitMethod::Amounts) => ja!(
                            "billing.variable_amount_share",
                            amount = record::grouped_number(
                                &form.amounts.get(id).cloned().unwrap_or_default()
                            )
                        ),
                    };
                    ja!(
                        "billing.variable_person",
                        allocation = allocation,
                        name = variable_person_name(people, id)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            ja!(
                "billing.variable_details",
                payer = variable_person_name(people, &form.payer),
                people = lines
            )
        }
    })
}
pub fn terms_summary(terms: &BillingTerms) -> UiResult<String> {
    Ok(match terms {
        BillingTerms::Fixed(t) => record::summary(&t.preview())?,
        BillingTerms::Variable(t) => format!(
            "{}\n{}",
            ja!("billing.variable_heading", title = t.form().title),
            terms_details(terms)?
        ),
    })
}
fn split_text(
    form: &roomshare_domain::expense::ExpenseForm,
    people: &[roomshare_application::record::Person],
) -> String {
    let name = |id: &str| {
        people
            .iter()
            .find(|p| p.id().as_str() == id)
            .map(|p| {
                crate::member_display::name(
                    p.id(),
                    p.name().as_str(),
                    people.iter().map(|p| (p.id(), p.name().as_str())),
                )
            })
            .unwrap_or_else(|| id.to_owned())
    };
    match form.split {
        Some(SplitMethod::Share(ShareSplit::Equal)) | None => ja!("expense.split.equal").into(),
        Some(SplitMethod::Share(ShareSplit::Ratio)) => format!(
            "{} {}",
            ja!("expense.split.ratio"),
            form.participants
                .iter()
                .map(|id| format!(
                    "{}:{}",
                    name(id),
                    form.ratios.get(id).cloned().unwrap_or_default()
                ))
                .collect::<Vec<_>>()
                .join("、")
        ),
        Some(SplitMethod::Amounts) => format!(
            "{} {}",
            ja!("expense.split.amounts"),
            form.participants
                .iter()
                .map(|id| format!(
                    "{}:{}円",
                    name(id),
                    record::grouped_number(&form.amounts.get(id).cloned().unwrap_or_default())
                ))
                .collect::<Vec<_>>()
                .join("、")
        ),
    }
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
    let v = json!({"custom_id":format!("v1:b:amountsubmit:{}",s.id),"title":ja!("billing.register_amount"),"components":[field(ja!("expense.field.amount"),"amount",value,100,Some(ja!("billing.amount_example")))]});
    record::validate_modal(&v)?;
    Ok(v)
}
pub fn occurrence_buttons(
    o: BillingOccurrence,
    allow_registration: bool,
    detail: bool,
) -> Vec<Value> {
    let mut buttons = vec![];
    if allow_registration {
        buttons.push(primary_button(
            ja!("billing.register_amount"),
            &format!("v1:b:register:{}:{}", o.rule.get(), o.month),
        ));
    }
    buttons.push(button(
        ja!("billing.skip"),
        &format!(
            "v1:b:{}:{}:{}",
            if detail { "skipdetail" } else { "skip" },
            o.rule.get(),
            o.month
        ),
    ));
    buttons
}
pub fn request(
    rule: &BillingRule,
    o: BillingOccurrence,
    members: &[roomshare_application::record::Member],
) -> UiResult<Value> {
    let form = rule.terms.form();
    let payer = members
        .iter()
        .find(|m| m.id().as_str() == form.payer)
        .ok_or(Problem::Ui(ja!("form.invalid_field")))?;
    let displayed = members
        .iter()
        .filter(|m| {
            m.id().as_str() == form.payer
                || form.participants.iter().any(|id| id == m.id().as_str())
        })
        .map(|m| roomshare_application::record::Person::new(m.id().clone(), m.name().clone()))
        .collect::<Vec<_>>();
    let name = |id: &str| {
        displayed
            .iter()
            .find(|p| p.id().as_str() == id)
            .map(|p| {
                crate::member_display::name(
                    p.id(),
                    p.name().as_str(),
                    displayed.iter().map(|p| (p.id(), p.name().as_str())),
                )
            })
            .unwrap_or_else(|| id.to_owned())
    };
    let mut v = embed_message(
        &ja!("billing.request_title", title = form.title),
        &ja!(
            "billing.request",
            payer = name(&form.payer),
            people = form
                .participants
                .iter()
                .map(|id| name(id))
                .collect::<Vec<_>>()
                .join("、"),
            period = occurrence_period(o)?,
            split = split_text(&form, &displayed)
        ),
        COLOR_ACCOUNTING,
        vec![occurrence_buttons(o, true, false)],
    );
    v["content"] = json!(payer
        .discord()
        .map(|id| format!("<@{id}>"))
        .unwrap_or_default());
    v["allowed_mentions"] = json!({"parse":[],"users":payer.discord().map(|id|vec![id.to_string()]).unwrap_or_default()});
    checked(v)
}
/// 定期設定作成の公開投稿。照合用IDは詳細画面だけに置く。
pub fn created(rule: &BillingRule) -> UiResult<Value> {
    let form = rule.terms.form();
    let title = match rule.terms.kind() {
        BillingKind::Fixed => ja!(
            "billing.created_fixed",
            amount = record::grouped_number(&form.amount),
            title = form.title
        ),
        BillingKind::Variable => ja!("billing.created_variable", title = form.title),
    };
    checked(embed_message(
        &title,
        &format!(
            "{}\n\n{}",
            terms_details(&rule.terms)?,
            schedule_summary(&rule.terms)?
        ),
        COLOR_ACCOUNTING,
        vec![vec![button(
            ja!("expense.detail"),
            &format!("v1:b:detail:{}", rule.no.get()),
        )]],
    ))
}
/// 定期設定終了の公開投稿。照合用IDは詳細画面だけに置く。
pub fn ended(rule: &BillingRule, post: &BillingEndingPost) -> UiResult<Value> {
    if post.rule != rule.no {
        return Err(Problem::Ui(ja!("confirmation.mismatch")));
    }
    let occurrence = rule
        .occurrence(post.last_month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let period = occurrence_period(occurrence)?;
    checked(embed_message(
        &ja!("billing.ended_post_title", title = rule.terms.form().title),
        &ja!(
            "billing.ended_post_body",
            actor = record::actor(roomshare_domain::Actor::Member(post.actor)),
            at = format_jst_datetime(post.at)?,
            period = period
        ),
        COLOR_MUTED,
        vec![vec![button(
            ja!("expense.detail"),
            &format!("v1:b:detail:{}", rule.no.get()),
        )]],
    ))
}
/// L05の解決後は通知先と操作部品を消す。
pub fn request_result(
    rule: &BillingRule,
    o: BillingOccurrence,
    resolution: RequestResolution<'_>,
) -> UiResult<Value> {
    let (skipped, line) = match resolution {
        RequestResolution::Skipped(skip) => (
            true,
            ja!(
                "billing.request_skipped",
                actor = format!("<@{}>", skip.actor),
                at = record::seconds(skip.at)
            ),
        ),
        RequestResolution::Registered(event) => {
            let r = event
                .receipt()
                .ok_or(Problem::Ui(ja!("draft.unavailable")))?;
            let amount = match &r.preview {
                roomshare_application::record::Preview::Expense { expense, .. } => {
                    record::grouped_number(&expense.terms().amount().as_integer().to_string())
                }
                roomshare_application::record::Preview::Adjustment { .. } => {
                    return Err(Problem::Ui(ja!("draft.unavailable")))
                }
            };
            (
                false,
                ja!(
                    "billing.request_registered",
                    actor = record::actor(event.actor()),
                    amount = amount,
                    at = record::seconds(r.at)
                ),
            )
        }
    };
    resolved_request(rule, o, skipped, &line)
}

/// L05の解決後は通知先と操作部品を消す。
pub fn resolved_request(
    rule: &BillingRule,
    o: BillingOccurrence,
    skipped: bool,
    line: &str,
) -> UiResult<Value> {
    checked(embed_message(
        &ja!(
            "billing.request_result_title",
            icon = if skipped { "" } else { "✅ " },
            period = occurrence_period(o)?,
            title = rule.terms.form().title
        ),
        line,
        if skipped { COLOR_MUTED } else { COLOR_SUCCESS },
        vec![],
    ))
}

pub fn skip_confirmation(
    rule: &BillingRule,
    o: BillingOccurrence,
    id: &str,
    detail: bool,
) -> UiResult<Value> {
    let at = rule
        .terms
        .schedule()
        .occurrence(o.month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?
        .at;
    with_rule_id(
        embed_message(
            ja!("billing.skip_title"),
            &ja!(
                "billing.skip_confirmation",
                datetime = format_jst_datetime(at)?,
                period = occurrence_period(o)?,
                title = rule.terms.form().title
            ),
            COLOR_CONFIRM,
            vec![
                vec![danger_button(
                    ja!("billing.confirm_skip"),
                    &format!("v1:b:skipconfirm:{id}"),
                )],
                vec![button(
                    if detail {
                        ja!("billing.back_occurrence")
                    } else {
                        ja!("billing.quit")
                    },
                    &if detail {
                        format!("v1:b:occurrence:{}:{}", o.rule.get(), o.month)
                    } else {
                        "v1:b:quit".into()
                    },
                )],
            ],
        ),
        rule.no,
    )
}

pub fn state_text(state: OccurrenceState) -> &'static str {
    match state {
        OccurrenceState::Pending => ja!("billing.pending"),
        OccurrenceState::Registered => ja!("expense.registered"),
        OccurrenceState::NoCharge => ja!("billing.no_charge"),
        OccurrenceState::Cancelled => ja!("billing.cancelled"),
    }
}
pub fn occurrences(
    no: BillingRuleNo,
    title: &str,
    rows: &[(BillingOccurrence, OccurrenceState)],
    total: usize,
    page: usize,
) -> UiResult<Value> {
    let page = page.min(total.saturating_sub(1) / 5);
    let mut lines = vec![];
    let mut options = vec![];
    for (o, state) in rows {
        let period = occurrence_period(*o)?;
        lines.push(ja!(
            "billing.occurrence_item",
            period = period,
            state = state_text(*state)
        ));
        options.push(option(
            &period,
            &format!("v1:b:occurrence:{}:{}", no.get(), o.month),
            state_text(*state),
        ));
    }
    if total == 0 {
        lines.push(ja!("billing.occurrences_empty").into());
    }
    let mut navigation = vec![];
    if page > 0 {
        navigation.push(button(
            ja!("change.previous"),
            &format!("v1:b:occurrences:{}:{}", no.get(), page - 1),
        ));
    }
    if (page + 1) * 5 < total {
        navigation.push(button(
            ja!("change.next"),
            &format!("v1:b:occurrences:{}:{}", no.get(), page + 1),
        ));
    }
    navigation.push(button(
        ja!("billing.back"),
        &format!("v1:b:detail:{}", no.get()),
    ));
    let selection = if options.is_empty() {
        vec![]
    } else {
        vec![select_menu(
            "v1:b:occurrences:pick",
            ja!("billing.occurrences_placeholder"),
            options,
        )]
    };
    with_rule_id(
        embed_message(
            &paged_title(
                &ja!("billing.occurrences_title", title = title),
                total,
                5,
                page,
            ),
            &lines.join("\n"),
            COLOR_ACCOUNTING,
            vec![selection, navigation],
        ),
        no,
    )
}
pub fn occurrence_detail(
    rule: &BillingRule,
    o: BillingOccurrence,
    state: OccurrenceState,
    key: Option<&str>,
    page: usize,
) -> UiResult<Value> {
    let scheduled = rule
        .terms
        .schedule()
        .occurrence(o.month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let mut lines = vec![plan(scheduled)?, state_text(state).into()];
    let mut primary = vec![];
    if state == OccurrenceState::Pending && rule.ending.is_none_or(|last| o.month <= last) {
        primary.push(primary_button(
            ja!("billing.register_amount"),
            &format!("v1:b:register:{}:{}", o.rule.get(), o.month),
        ));
    }
    if let Some(key) = key {
        primary.push(button(ja!("expense.detail"), &format!("v1:e:detail:{key}")));
    }
    let skip = if state.allows_skip() {
        vec![danger_button(
            ja!("billing.skip"),
            &format!("v1:b:skipdetail:{}:{}", o.rule.get(), o.month),
        )]
    } else {
        vec![]
    };
    if let Some(last) = rule.ending {
        if o.month > last {
            lines.push(ja!(
                "billing.ended_request",
                month = ja!("billing.month", month = last.month(), year = last.year())
            ));
        }
    }
    let color = match state {
        OccurrenceState::Pending => COLOR_ACCOUNTING,
        OccurrenceState::Registered => COLOR_SUCCESS,
        OccurrenceState::NoCharge => COLOR_MUTED,
        OccurrenceState::Cancelled => COLOR_DANGER,
    };
    with_rule_id(
        record::paged_embed_message(
            &ja!(
                "billing.occurrence_title",
                period = occurrence_period(o)?,
                title = rule.terms.form().title
            ),
            &lines.join("\n"),
            color,
            vec![
                primary,
                skip,
                vec![button(
                    ja!("billing.back"),
                    &format!("v1:b:detail:{}", o.rule.get()),
                )],
            ],
            &format!("v1:b:occurrencetext:{}:{}", o.rule.get(), o.month),
            page,
        ),
        rule.no,
    )
}

pub fn blocked(block: &OccurrenceBlock) -> UiResult<Value> {
    Ok(match block {
        OccurrenceBlock::AlreadyRegistered { record } => embed_message(
            ja!("message.error_title"),
            ja!("billing.already_registered"),
            COLOR_CONFIRM,
            vec![
                vec![button(
                    ja!("expense.detail"),
                    &format!("v1:e:detail:{}", record.as_str()),
                )],
                vec![danger_button(
                    ja!("change.cancel"),
                    &format!("v1:r:change:{}:cancel", record.as_str()),
                )],
            ],
        ),
        OccurrenceBlock::Cancelled { occurrence } => embed_message(
            ja!("message.error_title"),
            ja!("billing.cancelled"),
            COLOR_DANGER,
            vec![occurrence_buttons(*occurrence, false, false)],
        ),
        OccurrenceBlock::NoCharge { rule } => embed_message(
            ja!("message.error_title"),
            ja!("billing.no_charge"),
            COLOR_CONFIRM,
            vec![vec![button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", rule.get()),
            )]],
        ),
        OccurrenceBlock::Ended { occurrence, last } => {
            let month = ja!("billing.month", month = last.month(), year = last.year());
            embed_message(
                ja!("message.error_title"),
                &ja!("billing.ended_request", month = month),
                COLOR_CONFIRM,
                vec![occurrence_buttons(*occurrence, false, false)],
            )
        }
    })
}

pub fn screen(screen: &BillingScreen) -> UiResult<Value> {
    match screen {
        BillingScreen::List { rules, page } => list(rules, *page),
        BillingScreen::ChooseKind => Ok(choose_kind()),
        BillingScreen::DraftChoice { session } => Ok(embed_message(
            ja!("billing.draft_choice"),
            "",
            COLOR_CONFIRM,
            vec![
                vec![primary_button(
                    ja!("billing.resume"),
                    &format!("v1:b:resume:{}", session.id),
                )],
                vec![danger_button(
                    ja!("draft.discard"),
                    &format!("v1:b:discard:{}", session.id),
                )],
            ],
        )),
        BillingScreen::OtherDraftExists => Ok(embed_message(
            ja!("billing.draft_choice"),
            ja!("draft.already_exists"),
            COLOR_CONFIRM,
            vec![vec![primary_button(ja!("billing.resume"), "v1:r:resume")]],
        )),
        BillingScreen::Ready(session) => Ok(ready(session)),
        BillingScreen::Confirmation { session, now, page } => {
            confirmation_page(session, *now, *page)
        }
        BillingScreen::Created { rule } => Ok(record::message(
            ja!("billing.create_result"),
            vec![button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", rule.get()),
            )],
        )),
        BillingScreen::Detail {
            rule,
            next,
            recent,
            waiting,
            delivery,
            page,
        } => detail(rule, *next, recent, waiting, *delivery, *page),
        BillingScreen::EndConfirmation {
            session,
            after,
            page,
        } => end_confirmation(session, after, *page),
        BillingScreen::Ended => Ok(record::message(
            ja!("billing.ended_result"),
            vec![button(ja!("billing.back"), "v1:b:list:0")],
        )),
        BillingScreen::Discarded => Ok(record::message(
            ja!("draft.discarded"),
            vec![primary_button(ja!("billing.new"), "v1:b:new")],
        )),
        BillingScreen::Occurrences {
            rule,
            title,
            rows,
            total,
            page,
        } => occurrences(*rule, title, rows, *total, *page),
        BillingScreen::OccurrenceDetail {
            rule,
            occurrence,
            state,
            record,
            page,
        } => occurrence_detail(
            rule,
            *occurrence,
            *state,
            record.as_ref().map(|k| k.as_str()),
            *page,
        ),
        BillingScreen::AmountReady {
            session,
            rule_title,
            occurrence,
        } => Ok(message_rows(
            &ja!(
                "billing.amount_ready",
                period = occurrence_period(*occurrence)?,
                title = rule_title
            ),
            vec![
                vec![primary_button(
                    ja!("form.open"),
                    &format!("v1:b:amountopen:{}", session.id),
                )],
                vec![button(ja!("preparation.leave"), "v1:n:account")],
            ],
        )),
        BillingScreen::SkipConfirmation {
            rule,
            occurrence,
            confirmation,
            source,
        } => skip_confirmation(
            rule,
            *occurrence,
            confirmation.as_str(),
            matches!(source, SkipSource::Detail),
        ),
        BillingScreen::SkipResult { rule } => Ok(record::message(
            ja!("billing.skip_result"),
            vec![button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", rule.get()),
            )],
        )),
        BillingScreen::QuitSkip => Ok(record::message(
            ja!("billing.quit_result"),
            vec![button(ja!("billing.back"), "v1:b:list:0")],
        )),
        BillingScreen::Blocked(block) => blocked(block),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn 長い登録依頼でも_支払者メンションを本文に残し_詳細を埋め込みに示す() {
        let discord = roomshare_domain::member::DiscordUserId::parse("100000000000000003").unwrap();
        let members: Vec<_> = (1..=25)
            .map(|i| {
                roomshare_application::record::Member::new(
                    roomshare_domain::MemberId::parse(&format!("M-{i}")).unwrap(),
                    roomshare_domain::member::DisplayName::parse(&("😀".repeat(32))).unwrap(),
                    Some(discord),
                    roomshare_domain::member::Participation::Active,
                )
            })
            .collect();
        let input = BillingInput {
            kind: BillingKind::Variable,
            expense: roomshare_domain::expense::ExpenseForm {
                title: "𠮷".repeat(100),
                payer: "M-1".into(),
                participants: members.iter().map(|m| m.id().as_str().to_owned()).collect(),
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..Default::default()
            },
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        };
        let rule = BillingRule {
            no: BillingRuleNo::new(1).unwrap(),
            terms: input.validate(&members).unwrap(),
            ending: None,
        };
        let o = rule
            .occurrence(BillingMonth::parse("2026-11").unwrap())
            .unwrap();
        let title = format!("金額の登録をお願いします：{}", "𠮷".repeat(100));
        let payer = format!("支払った人：{}（M-1）", "😀".repeat(32));
        let people = (1..=25)
            .map(|i| format!("{}（M-{i}）", "😀".repeat(32)))
            .collect::<Vec<_>>()
            .join("、");
        let description =
            format!("対象：2026年11月分\n{payer}\n負担する人：{people}\n分け方：均等");
        assert!(description.encode_utf16().count() + title.encode_utf16().count() > 2000);
        let v = request(&rule, o, &members).unwrap();
        record::validate_message(&v).unwrap();
        assert_eq!(v["content"], format!("<@{discord}>"));
        assert_eq!(
            v["allowed_mentions"],
            json!({"parse":[],"users":[discord.to_string()]})
        );
        assert_eq!(v["embeds"][0]["title"], title);
        assert_eq!(v["embeds"][0]["color"], COLOR_ACCOUNTING);
        assert_eq!(v["embeds"][0]["description"], description);
        assert!(!description.contains("R-1"));
        assert!(!description.contains("<@"));
        assert_eq!(v["components"][0]["components"][0]["style"], 1);
    }
    #[test]
    fn アカウントが結びついていない支払者は_名前だけを示してメンションしない() {
        let member = roomshare_application::record::Member::new(
            roomshare_domain::MemberId::parse("M-1").unwrap(),
            roomshare_domain::member::DisplayName::parse("現金担当").unwrap(),
            None,
            roomshare_domain::member::Participation::Active,
        );
        let input = BillingInput {
            kind: BillingKind::Variable,
            expense: roomshare_domain::expense::ExpenseForm {
                title: "電気代".into(),
                payer: "M-1".into(),
                participants: vec!["M-1".into()],
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..Default::default()
            },
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        };
        let rule = BillingRule {
            no: BillingRuleNo::new(1).unwrap(),
            terms: input.validate(std::slice::from_ref(&member)).unwrap(),
            ending: None,
        };
        let o = rule
            .occurrence(BillingMonth::parse("2026-11").unwrap())
            .unwrap();
        let v = request(&rule, o, &[member]).unwrap();
        record::validate_message(&v).unwrap();
        assert_eq!(v["content"], "");
        assert_eq!(v["allowed_mentions"], json!({"parse":[],"users":[]}));
        assert_eq!(v["embeds"][0]["title"], "金額の登録をお願いします：電気代");
        assert_eq!(
            v["embeds"][0]["description"],
            "対象：2026年11月分\n支払った人：現金担当\n負担する人：現金担当\n分け方：均等"
        );
    }
}

pub mod route;

pub enum RequestResolution<'a> {
    Skipped(&'a BillingSkip),
    Registered(&'a roomshare_application::ledger::LedgerEvent),
}

pub fn problem_screen(id: &str, text: &str) -> Value {
    let route = id.strip_prefix("v1:b:").unwrap_or("");
    let retry = route
        .strip_prefix("amountsubmit:")
        .map(|sid| format!("amountopen:{sid}"))
        .or_else(|| route.strip_prefix("m:").map(|sid| format!("o:{sid}")))
        .unwrap_or_else(|| route.to_string());
    embed_message(
        ja!("message.error_title"),
        text,
        COLOR_DANGER,
        vec![vec![
            button(ja!("result.recheck"), &format!("v1:b:{retry}")),
            button(ja!("billing.back"), "v1:b:list:0"),
        ]],
    )
}
