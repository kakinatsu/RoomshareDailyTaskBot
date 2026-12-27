use crate::discord::{
    button, danger_button, embed_message, message, message_rows, primary_button, validation,
    COLOR_CONFIRM, COLOR_DANGER,
};
use crate::error::{Problem, UiResult};
use roomshare_application::billing::flow::{BillingScreen, SkipSource};
use serde_json::Value;

mod confirmation;
mod form;
mod occurrence;
mod post;
pub mod route;
mod rule;
mod schedule;
mod terms;

pub use confirmation::{confirmation, confirmation_page, end_confirmation};
pub use form::{amount_modal, choose_kind, modal, parse_people, ready, shared_session, texts};
pub use occurrence::{
    blocked, occurrence_buttons, occurrence_detail, occurrences, skip_confirmation, state_text,
};
pub use post::{created, ended, request, request_result, resolved_request, RequestResolution};
pub use rule::{detail, list};
pub use schedule::{occurrence_label, occurrence_period};
pub use terms::terms_summary;

pub fn unavailable() -> Problem {
    Problem::Ui(ja!("draft.unavailable"))
}

fn checked(v: Value) -> UiResult<Value> {
    validation::validate_message(&v)?;
    Ok(v)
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
        BillingScreen::Created { rule } => Ok(message(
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
        BillingScreen::Ended => Ok(message(
            ja!("billing.ended_result"),
            vec![button(ja!("billing.back"), "v1:b:list:0")],
        )),
        BillingScreen::Discarded => Ok(message(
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
        BillingScreen::SkipResult { rule } => Ok(message(
            ja!("billing.skip_result"),
            vec![button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", rule.get()),
            )],
        )),
        BillingScreen::QuitSkip => Ok(message(
            ja!("billing.quit_result"),
            vec![button(ja!("billing.back"), "v1:b:list:0")],
        )),
        BillingScreen::Blocked(block) => blocked(block),
    }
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
