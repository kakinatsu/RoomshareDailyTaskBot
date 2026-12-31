//! 会計チャンネルへの公開投稿。
use super::change::{
    change_person, changed_fields, changed_shares, delta_summary, reason_line, total,
    with_settled_notice,
};
use super::route::{BrowseRoute, RecordDetailView};
use super::summary::{expense_date, expense_person, long_date, preview_name, summary};
use super::{amount_text, expense_of, invalid};
use crate::amount::grouped_number;
use crate::discord::validation::validate_message;
use crate::discord::{
    actor, button, embed_message, message, seconds, COLOR_ACCOUNTING, COLOR_CONFIRM, COLOR_DANGER,
    COLOR_SUCCESS,
};
use crate::error::UiResult;
use roomshare_application::record::{AdjustmentDraft, Preview, Receipt};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::RecordFamily;
use serde_json::{json, Value};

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
        date = expense_date(r).map(long_date).ok_or_else(invalid)?,
        payer_name = preview_name(&r.preview, form.terms().payer(), payer.as_str()),
        people = people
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
            &BrowseRoute::detail(r.record(), RecordDetailView::Top).custom_id(),
        )]],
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
                &BrowseRoute::detail(r.record(), RecordDetailView::Top).custom_id(),
            ),
            button(
                ja!("change.event_detail"),
                &BrowseRoute::event(&r.confirmation, 0).custom_id(),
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
            &BrowseRoute::detail(r.record(), RecordDetailView::Top).custom_id(),
        )]],
    );
    validate_message(&v)?;
    Ok(v)
}
