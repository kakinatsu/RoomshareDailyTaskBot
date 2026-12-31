use super::route::{prepare_id, BrowseRoute};
use crate::billing::route::BillingRoute;
use crate::discord::route::MenuRoute;
use crate::discord::{button, message_rows, primary_button};
use crate::login::LoginRoute;
use crate::task::route::TaskEntry;
use roomshare_application::record::flow::Entry;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebUi {
    Open,
    /// まだ使い始めていない。
    Closed,
}

pub fn menu(web: WebUi) -> Value {
    let mut second = vec![button(
        ja!("menu.resume_draft"),
        &prepare_id(&Entry::Resume),
    )];
    match web {
        WebUi::Open => second.push(button(ja!("menu.web"), LoginRoute::Link.custom_id())),
        WebUi::Closed => {}
    }
    message_rows(
        ja!("menu.home_title"),
        vec![
            vec![
                primary_button(ja!("task.tasks"), &TaskEntry::Menu.custom_id()),
                primary_button(ja!("menu.accounting"), &MenuRoute::Account.custom_id()),
            ],
            second,
        ],
    )
}

pub fn account() -> Value {
    message_rows(
        ja!("menu.account_title"),
        vec![
            vec![
                primary_button(
                    ja!("menu.temporary_payments"),
                    &MenuRoute::Temporary.custom_id(),
                ),
                primary_button(ja!("menu.balances"), &BrowseRoute::Balances.custom_id()),
            ],
            vec![
                button(
                    ja!("billing.list_title"),
                    &BillingRoute::List(0).custom_id(),
                ),
                button(
                    ja!("accounting.history"),
                    &BrowseRoute::History(0).custom_id(),
                ),
            ],
            vec![button(
                ja!("menu.back_to_home"),
                &MenuRoute::Home.custom_id(),
            )],
        ],
    )
}

pub fn temporary() -> Value {
    message_rows(
        ja!("menu.temporary_title"),
        vec![
            vec![
                primary_button(ja!("expense.register"), &prepare_id(&Entry::New)),
                button(
                    ja!("adjustment.open"),
                    &prepare_id(&Entry::Adjustment(None)),
                ),
            ],
            vec![button(
                ja!("menu.back_to_account"),
                &MenuRoute::Account.custom_id(),
            )],
        ],
    )
}
