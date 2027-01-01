//! Discord の対話。入力欄の段・下書き・確認を経て、業務の手順を1件ずつ進める。
//!
//! フォームの欄の数と応答の期限に合わせた進め方なので、ほかの入口（WebUI）からは使わない。
//! 業務層と同じく、serde・Discord の通信・D1 には依存しない。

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
pub mod record;
