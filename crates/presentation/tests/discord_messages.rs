#![allow(
    clippy::unwrap_used,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
use roomshare_presentation::discord::validation;
use roomshare_presentation::{
    discord::{self, *},
    error::Problem,
};
use serde_json::json;

#[test]
fn テキスト画面への更新は前画面の埋め込みを消す() {
    assert_eq!(
        discord::message("本文", vec![]),
        json!({
            "content":"本文", "embeds":[], "components":[], "allowed_mentions":{"parse":[]}
        })
    );
}

#[test]
fn 本文も埋め込みもないメッセージは画面構造エラーになる() {
    assert_eq!(
        validation::validate_message(&json!({"content":"", "embeds":[], "components":[]})),
        Err(Problem::Ui("画面構造エラー"))
    );
}

#[test]
fn 本文が空でも有効な埋め込みだけで表示できる() {
    assert_eq!(
        validation::validate_message(&json!({
            "content":"", "embeds":[{"title":"確認", "description":"内容"}], "components":[]
        })),
        Ok(())
    );
}

#[test]
fn 埋め込みの上限は絵文字を含めutf16で数え見出しも合計に含める() {
    let message = |embeds| json!({"content":"", "embeds":embeds, "components":[]});
    let too_long = Err(Problem::Ui("表示が長すぎます。入力は保持しています。"));
    for (embeds, expected) in [
        (json!([{"title":"😀".repeat(128)}]), Ok(())),
        (json!([{"title":"😀".repeat(129)}]), too_long),
        (json!([{"description":"😀".repeat(2048)}]), Ok(())),
        (
            json!([{"description":format!("{}a", "😀".repeat(2048))}]),
            too_long,
        ),
        (
            json!([{"title":"t".repeat(256), "description":"a".repeat(4096)}, {"description":"b".repeat(1648)}]),
            Ok(()),
        ),
        (
            json!([{"title":"t".repeat(256), "description":"a".repeat(4096)}, {"description":"b".repeat(1649)}]),
            too_long,
        ),
        (
            json!([{"description":"a".repeat(4096),"footer":{"text":"b".repeat(1905)}}]),
            too_long,
        ),
        (
            json!([{"description":"a".repeat(4096),"fields":[{"name":"b", "value":"c".repeat(1904)}]}]),
            too_long,
        ),
        (json!(vec![json!({"title":"t"}); 11]), too_long),
        (json!([{}]), Err(Problem::Ui("画面構造エラー"))),
        (
            json!([{"description":123}]),
            Err(Problem::Ui("画面構造エラー")),
        ),
    ] {
        assert_eq!(
            validation::validate_message(&message(embeds.clone())),
            expected,
            "{embeds}"
        );
    }
}

#[test]
fn 長文は行単位で埋め込みを分け全ての文字を保持する() {
    let text = format!("{}\n{}", "あ".repeat(3000), "😀".repeat(1400));
    let screen = discord::embed_message("見出し", &text, discord::COLOR_CONFIRM, vec![vec![]]);
    assert_eq!(
        screen,
        json!({
            "content":"", "embeds":[
                {"title":"見出し", "description":format!("{}\n", "あ".repeat(3000)), "color":0xF59E0B},
                {"description":"😀".repeat(1400), "color":0xF59E0B}
            ], "components":[], "allowed_mentions":{"parse":[]}
        })
    );
    assert_eq!(validation::validate_message(&screen), Ok(()));
    assert_eq!(
        discord::text_parts(&"😀".repeat(2050), 4096),
        vec!["😀".repeat(2048), "😀".repeat(2)]
    );
}

#[test]
fn 見出しが256単位を超えるときも全文を説明に残して表示できる() {
    let title = format!("{}　{}円", "😀".repeat(100), "9".repeat(100));
    let screen = discord::embed_message(&title, "内訳", discord::COLOR_SUCCESS, vec![]);
    assert_eq!(validation::validate_message(&screen), Ok(()));
    assert_eq!(
        screen["embeds"][0]["description"],
        format!("### {title}\n\n内訳")
    );
    assert!(
        screen["embeds"][0]["title"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .count()
            <= 256
    );
}

#[test]
fn 選択メニューはutf16上限とascii識別子と件数と一意性と行の占有を検証する() {
    let valid = message_rows(
        "履歴",
        vec![vec![select_menu(
            "id",
            "項目",
            vec![select_option("項目", "value", "補足")],
        )]],
    );
    let bad = Err(Problem::Ui("ボタン構造エラー"));
    // Boundary inputs are changed on the wire so helper truncation cannot mask invalid definitions.
    let cases = vec![
        (
            "/components/0/components/0/custom_id",
            json!("a".repeat(100)),
            Ok(()),
        ),
        (
            "/components/0/components/0/custom_id",
            json!("a".repeat(101)),
            bad,
        ),
        ("/components/0/components/0/custom_id", json!("あ"), bad),
        ("/components/0/components/0/custom_id", json!(""), bad),
        (
            "/components/0/components/0/placeholder",
            json!("😀".repeat(75)),
            Ok(()),
        ),
        (
            "/components/0/components/0/placeholder",
            json!(format!("{}a", "😀".repeat(75))),
            bad,
        ),
        ("/components/0/components/0/placeholder", json!(1), bad),
        (
            "/components/0/components/0/options/0/label",
            json!("😀".repeat(50)),
            Ok(()),
        ),
        (
            "/components/0/components/0/options/0/label",
            json!("😀".repeat(51)),
            bad,
        ),
        ("/components/0/components/0/options/0/label", json!(""), bad),
        (
            "/components/0/components/0/options/0/value",
            json!("😀".repeat(50)),
            Ok(()),
        ),
        (
            "/components/0/components/0/options/0/value",
            json!("😀".repeat(51)),
            bad,
        ),
        ("/components/0/components/0/options/0/value", json!(""), bad),
        (
            "/components/0/components/0/options/0/description",
            json!("😀".repeat(50)),
            Ok(()),
        ),
        (
            "/components/0/components/0/options/0/description",
            json!("😀".repeat(51)),
            bad,
        ),
        (
            "/components/0/components/0/options/0/description",
            json!(""),
            Ok(()),
        ),
        ("/components/0/components/0/options", json!([]), bad),
        (
            "/components/0/components/0/options",
            json!((0..25)
                .map(|n| select_option("項目", &n.to_string(), ""))
                .collect::<Vec<_>>()),
            Ok(()),
        ),
        (
            "/components/0/components/0/options",
            json!((0..26)
                .map(|n| select_option("項目", &n.to_string(), ""))
                .collect::<Vec<_>>()),
            bad,
        ),
        (
            "/components/0/components/0/options",
            json!([
                select_option("a", "same", ""),
                select_option("b", "same", "")
            ]),
            bad,
        ),
        (
            "/components/0/components",
            json!([
                select_menu("id", "項目", vec![select_option("a", "a", "")]),
                button("戻る", "back")
            ]),
            bad,
        ),
        (
            "/components",
            json!([{"type":1,"components":[select_menu("id","項目",vec![select_option("a","a","")])]},{"type":1,"components":[button("戻る","id")]}]),
            bad,
        ),
    ];
    for (pointer, value, expected) in cases {
        let mut v = valid.clone();
        *v.pointer_mut(pointer).unwrap() = value;
        assert_eq!(validation::validate_message(&v), expected, "{v}");
    }
    assert_eq!(
        shortened(&"😀".repeat(60), 100),
        format!("{}…", "😀".repeat(49))
    );
}
