use crate::discord::{button, message_rows, primary_button};
use crate::task::route::TaskEntry;
use serde_json::Value;

pub fn menu() -> Value {
    message_rows(
        ja!("menu.home_title"),
        vec![
            vec![
                primary_button(ja!("task.tasks"), &TaskEntry::Menu.custom_id()),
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
