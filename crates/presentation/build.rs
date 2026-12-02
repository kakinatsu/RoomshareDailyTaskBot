#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "文言が規則に合わなければビルドを止める"
)]
//! 文言の `ja!` を作る（locales/ja.json から）。
//! Worker の入口も同じ文言を使うので、使われていない文言の検査は、ここと Worker のどちらかで使われていればよいとする。
use std::{env, fs, path::Path};
#[path = "build_support/locales.rs"]
mod locales;
fn main() {
    let json = "locales/ja.json";
    let directories = ["src", "../worker/src"];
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
