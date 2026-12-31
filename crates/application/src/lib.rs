//! アプリケーション層。ドメインの規則を順に使う手順（ユースケース）を置く。
//! ドメイン層と同じく、serde・Discord・D1 には依存しない。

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

pub mod billing;
pub mod draft;
pub mod error;
pub mod ids;
pub mod ledger;
pub mod login;
pub mod member;
pub mod post;
pub mod record;
pub mod settlement;
pub mod task;
