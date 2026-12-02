#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "ビルド時の文言検査の失敗はビルドそのものを止める"
)]
//! 文言の `ja!` を作る。文言（locales/ja.json）と生成の手順は表示層（crates/presentation）にある。
//! Worker の入口も同じ文言を使うので、ここでも同じものを作る。
//! 使われていない文言の検査は、表示層と Worker のどちらかで使われていればよいとする。
use std::{env, fs, path::Path};
#[path = "../presentation/build_support/locales.rs"]
mod locales;
fn main() {
    let json = "../presentation/locales/ja.json";
    let directories = ["src", "../presentation/src"];
    println!("cargo:rerun-if-changed={json}");
    let mut sources = vec![];
    for directory in directories {
        println!("cargo:rerun-if-changed={directory}");
        sources.extend(locales::sources(Path::new(directory)));
    }
    let source = locales::generate(&fs::read_to_string(json).unwrap(), &sources)
        .unwrap_or_else(|e| panic!("invalid Japanese resources: {e}"));
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("ja.rs"),
        source,
    )
    .unwrap();
}
