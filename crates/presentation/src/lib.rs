//! 表示層。アプリ層の結果を Discord のメッセージとフォーム（JSON）にし、ボタンとフォームから届いた値を読む。
//!
//! 利用者に見せる文言は `ja!`（locales/ja.json から作る）で書く。

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "試験は前提が崩れたらその場で止まってよい"
    )
)]

include!(concat!(env!("OUT_DIR"), "/ja.rs"));

pub mod amount;
pub mod billing;
pub mod delivery;
pub mod discord;
pub mod error;
pub mod history;
pub mod login;
pub mod member;
mod member_display;
pub mod record;
pub mod settlement;
pub mod task;
