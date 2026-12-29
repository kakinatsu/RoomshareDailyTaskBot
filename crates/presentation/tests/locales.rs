#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    reason = "試験は前提が崩れたらその場で止まってよく、build_support/locales.rs の generate のみを使う"
)]
#[path = "../build_support/locales.rs"]
mod locales;
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

#[test]
fn rejects_duplicate_missing_unused_and_invalid_resources() {
    for (json, source, reason) in [
        (
            r#"{"menu.home":"a","menu.home":"b"}"#,
            "ja!(\"menu.home\")",
            "duplicate",
        ),
        (r#"{}"#, "ja!(\"menu.home\")", "missing locale key"),
        (r#"{"menu.home":"a"}"#, "", "unused locale key"),
        (
            r#"{"presentation_001":"a"}"#,
            "ja!(\"presentation_001\")",
            "purpose-based",
        ),
        (
            r#"{"menu.home":"{}"}"#,
            "ja!(\"menu.home\")",
            "named placeholder",
        ),
        (
            r#"{"menu.home":"{0}"}"#,
            "ja!(\"menu.home\")",
            "named placeholder",
        ),
        (
            r#"{"menu.home":"{title"}"#,
            "ja!(\"menu.home\")",
            "unclosed",
        ),
        (
            r#"{"menu.home":"title}"}"#,
            "ja!(\"menu.home\")",
            "unmatched",
        ),
        (r#"{"menu.home":1}"#, "ja!(\"menu.home\")", "string"),
    ] {
        let error = locales::generate(json, &[source.into()]).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
}

fn compiles(call: &str) -> std::process::Output {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::temp_dir().join(format!(
        "roomshare-locales-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&directory).unwrap();
    let generated = locales::generate(
        r#"{"expense.body":"{amount}円 {title} {title}"}"#,
        &["ja!(\"expense.body\")".into()],
    )
    .unwrap();
    let file = directory.join("main.rs");
    fs::write(&file, format!("{generated}\nfn main() {{ {call} }}")).unwrap();
    let compiled = Command::new("rustc")
        .arg("--edition=2021")
        .arg("--out-dir")
        .arg(&directory)
        .arg(file)
        .output()
        .unwrap();
    if compiled.status.success() {
        Command::new(directory.join(format!("main{}", std::env::consts::EXE_SUFFIX)))
            .output()
            .unwrap()
    } else {
        compiled
    }
}

#[test]
fn generated_calls_preserve_text_and_reject_placeholder_mismatches_at_compile_time() {
    let valid = compiles(
        r#"assert_eq!(ja!("expense.body", amount = 2100, title = "ラーメン"), "2100円 ラーメン ラーメン");"#,
    );
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    for call in [
        r#"let _ = ja!("expense.body", amount = 2100);"#,
        r#"let _ = ja!("expense.body", amount = 2100, name = "ラーメン");"#,
        r#"let _ = ja!("expense.body", amount = 2100, title = "ラーメン", extra = 1);"#,
    ] {
        let invalid = compiles(call);
        assert!(!invalid.status.success(), "accepted {call}");
        assert!(String::from_utf8_lossy(&invalid.stderr).contains("macro"));
    }
}

#[test]
fn 表示リソースの絵文字は4種類の状態だけに限定する() {
    let locale: std::collections::BTreeMap<String, String> =
        serde_json::from_str(include_str!("../locales/ja.json")).unwrap();
    for (key, value) in locale {
        let plain = value.replace(['✅', '❌', '⏳'], "").replace("⚠️", "");
        assert!(!plain.chars().any(|c| matches!(c,'\u{2300}'..='\u{23ff}'|'\u{2600}'..='\u{27ff}'|'\u{1f000}'..='\u{1faff}'|'↩'|'↪')),"{key}: {value}");
    }
}
