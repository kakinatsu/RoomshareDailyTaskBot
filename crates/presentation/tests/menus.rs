#![allow(
    clippy::unwrap_used,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
use roomshare_presentation::discord::validation;
use roomshare_presentation::{record, task};
use serde_json::json;

#[test]
fn 共通メニューは主操作と再開を別行にし既存の識別子を維持する() {
    assert_eq!(
        record::menu(record::WebUi::Closed),
        json!({
            "content":"### 共通メニュー", "embeds":[],
            "components":[
                {"type":1,"components":[
                    {"type":2,"style":1,"label":"タスク","custom_id":"v1:t:menu"},
                    {"type":2,"style":1,"label":"会計","custom_id":"v1:n:account"}
                ]},
                {"type":1,"components":[{"type":2,"style":2,"label":"下書きから再開","custom_id":"v1:r:resume"}]}
            ], "allowed_mentions":{"parse":[]}
        })
    );
}

#[test]
fn 共通メニューの2行目には_webuiを使える環境でだけ_web_で開くを足す() {
    let labels = |web| {
        record::menu(web)["components"][1]["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| json!([b["label"], b["custom_id"]]))
            .collect::<Vec<_>>()
    };
    let resume = json!(["下書きから再開", "v1:r:resume"]);
    assert_eq!(labels(record::WebUi::Closed), std::slice::from_ref(&resume));
    assert_eq!(
        labels(record::WebUi::Open),
        [resume, json!(["Web で開く", "v1:w:link"])]
    );
}

#[test]
fn メニューの主操作と戻る操作は別行で準備中は定期タスクだけに示す() {
    let rows = |screen: serde_json::Value| {
        screen["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row["components"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| json!([b["label"], b["style"], b["custom_id"]]))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(record::account()),
        vec![
            vec![
                json!(["一時支払い", 1, "v1:n:temporary"]),
                json!(["残高・精算", 1, "v1:e:balances"])
            ],
            vec![
                json!(["定期支払い", 2, "v1:b:list:0"]),
                json!(["履歴", 2, "v1:e:history:0"])
            ],
            vec![json!(["共通メニューに戻る", 2, "v1:n:home"])],
        ]
    );
    assert_eq!(
        rows(record::temporary()),
        vec![
            vec![
                json!(["立替登録", 1, "v1:r:new"]),
                json!(["残高調整", 2, "v1:r:adjust"])
            ],
            vec![json!(["会計メニューに戻る", 2, "v1:n:account"])],
        ]
    );
    let menu = task::menu();
    assert_eq!(menu["embeds"], json!([]));
    assert_eq!(menu["components"][0]["components"][1]["disabled"], true);
    assert_eq!(
        rows(menu.clone()),
        vec![
            vec![
                json!(["通常タスク", 1, "v1:t:list:0"]),
                json!(["定期タスク（準備中）", 2, "v1:n:unused599cd3f1f39b342"]),
                json!(["履歴", 2, "v1:t:history:0"])
            ],
            vec![json!(["共通メニューに戻る", 2, "v1:n:home"])],
        ]
    );
    for (screen, heading) in [
        (record::account(), "### 会計メニュー"),
        (record::temporary(), "### 一時支払い"),
        (menu, "### タスクメニュー"),
    ] {
        assert_eq!(validation::validate_message(&screen), Ok(()));
        assert_eq!(screen["content"], heading);
        assert_eq!(screen["embeds"], json!([]));
    }
}
