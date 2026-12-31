use crate::discord::route::{MenuRoute, RouteInput, RouteInteractionKind};
use crate::discord::{
    button, danger_button, embed_message, message, message_rows, primary_button, validation,
    COLOR_CONFIRM, COLOR_DANGER,
};
use crate::error::{Problem, UiResult};
use crate::record::route::prepare_id;
use roomshare_application::billing::flow::{BillingScreen, SkipSource};
use roomshare_application::record::flow::Entry;
use serde_json::Value;

use route::BillingRoute;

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
pub(crate) use schedule::format_jst_date;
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
                    &BillingRoute::Resume(session.id.clone()).custom_id(),
                )],
                vec![danger_button(
                    ja!("draft.discard"),
                    &BillingRoute::Discard(RouteInput::Valid(session.id.clone())).custom_id(),
                )],
            ],
        )),
        BillingScreen::OtherDraftExists => Ok(embed_message(
            ja!("billing.draft_choice"),
            ja!("draft.already_exists"),
            COLOR_CONFIRM,
            vec![vec![primary_button(
                ja!("billing.resume"),
                &prepare_id(&Entry::Resume),
            )]],
        )),
        BillingScreen::Ready(session) => Ok(ready(session)),
        BillingScreen::Confirmation { session, now, page } => {
            confirmation_page(session, *now, *page)
        }
        BillingScreen::Created { rule } => Ok(message(
            ja!("billing.create_result"),
            vec![button(
                ja!("expense.detail"),
                &BillingRoute::Detail(*rule, None).custom_id(),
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
            vec![button(
                ja!("billing.back"),
                &BillingRoute::List(0).custom_id(),
            )],
        )),
        BillingScreen::Discarded => Ok(message(
            ja!("draft.discarded"),
            vec![primary_button(
                ja!("billing.new"),
                &BillingRoute::New.custom_id(),
            )],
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
        } => occurrence_detail(rule, *occurrence, *state, record.as_ref(), *page),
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
                    &BillingRoute::AmountOpen(RouteInput::Valid(session.id.clone())).custom_id(),
                )],
                vec![button(
                    ja!("preparation.leave"),
                    &MenuRoute::Account.custom_id(),
                )],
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
            confirmation,
            matches!(source, SkipSource::Detail),
        ),
        BillingScreen::SkipResult { rule } => Ok(message(
            ja!("billing.skip_result"),
            vec![button(
                ja!("expense.detail"),
                &BillingRoute::Detail(*rule, None).custom_id(),
            )],
        )),
        BillingScreen::QuitSkip => Ok(message(
            ja!("billing.quit_result"),
            vec![button(
                ja!("billing.back"),
                &BillingRoute::List(0).custom_id(),
            )],
        )),
        BillingScreen::Blocked(block) => blocked(block),
    }
}

pub fn problem_screen(id: &str, text: &str) -> Value {
    // フォームの送信はやり直せないので、同じフォームを開くボタンに置き換える。
    let retry = match BillingRoute::parse(id, RouteInteractionKind::ModalSubmit) {
        Ok(BillingRoute::AmountSubmit(form)) => BillingRoute::AmountOpen(form).custom_id(),
        Ok(BillingRoute::Submit(form)) => BillingRoute::Open(form).custom_id(),
        Ok(_) | Err(_) => id.into(),
    };
    embed_message(
        ja!("message.error_title"),
        text,
        COLOR_DANGER,
        vec![vec![
            button(ja!("result.recheck"), &retry),
            button(ja!("billing.back"), &BillingRoute::List(0).custom_id()),
        ]],
    )
}
