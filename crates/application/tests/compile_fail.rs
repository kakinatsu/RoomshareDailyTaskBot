//! 型による防御が後から崩れていないことを、「コンパイルできないこと」で確かめる。
//! 期待するエラー文は `compile_fail/*.stderr`。Rust 1.91.0 の文面で固定している。
//! 文面を作り直すときは `TRYBUILD=overwrite cargo +1.91.0 test -p roomshare-application --test compile_fail`。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]

#[test]
fn type_guards_reject_invalid_code() {
    trybuild::TestCases::new().compile_fail("tests/compile_fail/*.rs");
}
