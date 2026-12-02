//! ドメイン層。業務の規則と値を、機能（メンバー、タスク、台帳、立替、残高調整、精算）ごとに置く。
//!
//! 入力も出力も Rust の型だけで表す。serde・Discord・D1 には依存しない
//! （`scripts/check_core_purity.py` が機械で確かめる）。
//!
//! 失敗は、業務ごとの enum で返す（例：[`member::MemberError`]）。
//! 利用者に見せる日本語の文言には、表示層が変換する。この crate は文言を持たない。

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::as_conversions,
        clippy::arithmetic_side_effects,
        reason = "試験は前提が崩れたらその場で止まってよい"
    )
)]

pub mod adjustment;
pub mod billing;
pub mod change;
mod error;
pub mod expense;
pub mod ledger;
pub mod member;
pub mod revision;
pub mod settlement;
pub mod task;
pub mod time;
mod value;

pub use error::AccountingError;
pub use expense::{AllocationSpec, ExpenseTerms};
pub use ledger::{
    AdjustmentReference, BalancedDelta, BookState, EventKind, EventMeta, ExpenseStatus,
    LedgerEvent, ManualBalanceAdjustment, Reason, RecordedEvent,
};
pub use settlement::{
    SettlementCheckpoint, SettlementDetails, SettlementPlan, SettlementReceipt, SettlementTarget,
    SettlementTransfer,
};
pub use value::{
    Actor, BookId, ExactAmount, MemberId, OperationId, PositiveYen, RecordId, SettlementId,
};
