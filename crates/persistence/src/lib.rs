//! 保存層。アプリ層の保存先（trait）を D1 で実装する。
//!
//! 保存形式（D1 の行と JSON）とドメイン層・アプリ層の型との変換はここだけが持ち、アプリ層には型だけを渡す。
//! D1 の読み書きは各モジュールの `d1` が持ち、wasm32 のときだけ作る。

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::as_conversions,
        clippy::arithmetic_side_effects,
        reason = "試験は前提が崩れたらその場で止まってよい"
    )
)]

pub mod billing;
#[cfg(target_arch = "wasm32")]
mod d1;
#[cfg(any(test, target_arch = "wasm32"))]
mod d1_number;
pub mod ledger;
pub mod login;
pub mod member;
pub mod record;
pub mod settlement;
mod stored;
pub mod task;
