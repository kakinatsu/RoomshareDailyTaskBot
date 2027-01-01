#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
mod common;
use common::screens::*;
use roomshare_application::ids::RequestKey;
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::*;
use roomshare_dialogue::record::cancellation;
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::revision::EventSeq;
use roomshare_presentation::discord::validation;
use roomshare_presentation::{discord::*, record};
use serde_json::json;

#[test]
fn 立替詳細は支払から始まり登録確認だけに件名と総額の見出しを残す() {
    let es = events("1201", 1);
    let v = render_detail(&es, "record1", 0).unwrap();
    assert_eq!(v["embeds"][0]["title"], "牛乳　1,201円");
    assert_eq!(body(&v), "支払：なつ\n\n> **なつ**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **たろう**　600¹⁄₂円（**−600**¹⁄₂円）\n\n-# ID: E-1 ・ <@1> ・ 1970/01/01（木）");
    assert!(record::summary(&es[0].receipt().unwrap().preview)
        .unwrap()
        .starts_with("### 牛乳　1,201円\n支払：なつ"));
}

#[test]
fn 立替と調整の詳細は末尾にだけidを示し取消済みを赤にして訂正取消を外す() {
    let adjustment = RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "1201".into(),
            reason: "導入分".into(),
        },
        reference: None,
    });
    for (input, title, id, date) in [
        (input("1201"), "牛乳　1,201円", "E-1", "1970/01/01（木）"),
        (adjustment, "残高調整　1,201円", "A-1", "<t:1:f>"),
    ] {
        let registered =
            LedgerEvent::of_record(EventSeq::new(1).unwrap(), by(), receipt(&input, 1)).unwrap();
        let active = render_detail(std::slice::from_ref(&registered), "record1", 0).unwrap();
        assert_eq!(active["embeds"][0]["title"], title);
        assert_eq!(active["embeds"][0]["color"], COLOR_ACCOUNTING);
        assert!(body(&active).ends_with(&format!("-# ID: {id} ・ <@1> ・ {date}")));
        assert_eq!(
            rows(&active),
            json!([
                [["訂正", 1], ["取消", 4]],
                [["残高調整", 2], ["会計メニューに戻る", 2]]
            ])
        );
        let cancelled = LedgerEvent::of_record(
            EventSeq::new(2).unwrap(),
            by(),
            changed(&input, ChangeIntent::Cancel),
        )
        .unwrap();
        let v = render_detail(&[registered, cancelled], "record1", 0).unwrap();
        assert_eq!(v["embeds"][0]["title"], format!("❌ {title}（取消済み）"));
        assert_eq!(v["embeds"][0]["color"], COLOR_DANGER);
        assert_eq!(
            rows(&v),
            json!([[["残高調整", 2], ["会計メニューに戻る", 2]]])
        );
        assert!(body(&v).contains("関連イベント"));
    }
}

#[test]
fn 取消理由は詳細へ戻れ赤い確認と公開返信に明細idや分け方を出さない() {
    let r = changed(&input("1201"), ChangeIntent::Cancel);
    let mut s = session(input("1201"));
    s.change = r.change().cloned();
    let choice = record::cancel_choice(&[(ReasonPreset::Mistake, s)]);
    assert_eq!(rows(&choice), json!([[["誤登録", 2]], [["詳細に戻る", 2]]]));
    assert_eq!(
        choice["components"][1]["components"][0]["custom_id"],
        "v1:e:detail:record1"
    );
    let c = cancellation(
        &RequestKey::parse("request").unwrap(),
        r.change().unwrap().clone(),
        at(),
    )
    .unwrap();
    let confirm = record::cancel_confirmation(&c).unwrap();
    assert_eq!(confirm["embeds"][0]["title"], "⚠️ 取消確認");
    assert_eq!(confirm["embeds"][0]["color"], COLOR_DANGER);
    assert!(body(&confirm).ends_with("-# ＋受取／−支払"));
    assert!(!body(&confirm).contains("E-1"));
    assert_eq!(
        rows(&confirm),
        json!([[["この明細を取り消す", 4]], [["詳細に戻る", 2]]])
    );
    let post = record::change_post(&r, by()).unwrap();
    assert_eq!(post["embeds"][0]["title"], "❌ 取消：牛乳");
    assert_eq!(post["embeds"][0]["color"], COLOR_DANGER);
    assert!(!body(&post).contains("分け方"));
    assert!(!body(&post).contains("E-1"));
    assert!(body(&post).ends_with("-# <@1> ・ <t:1:f>"));
    assert_eq!(rows(&post), json!([[["詳細", 2], ["変更の詳細", 2]]]));
    let detail = record::change_event_detail(&r, 0).unwrap();
    assert_eq!(detail["embeds"][0]["color"], COLOR_ACCOUNTING);
    assert_eq!(rows(&detail), json!([[["詳細に戻る", 2]]]));
}

#[test]
fn 訂正と調整の公開投稿は役割の色と末尾の操作者を示し記録idを隠す() {
    let adjustment = RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "1201".into(),
            reason: "導入分".into(),
        },
        reference: None,
    });
    let registered = receipt(&adjustment, 1);
    let corrected = changed(&adjustment, ChangeIntent::Correct);
    let cancelled = changed(&adjustment, ChangeIntent::Cancel);
    let expense = changed(&input("1201"), ChangeIntent::Correct);
    for (r, title, color) in [
        (registered, "残高調整　1,201円", COLOR_ACCOUNTING),
        (corrected, "訂正：残高調整", COLOR_CONFIRM),
        (cancelled, "❌ 取消：残高調整", COLOR_DANGER),
        (expense, "訂正：牛乳", COLOR_CONFIRM),
    ] {
        let v = if r.change().is_some() {
            record::change_post(&r, by()).unwrap()
        } else {
            record::public_post(&r, by()).unwrap()
        };
        assert_eq!(v["embeds"][0]["title"], title);
        assert_eq!(v["embeds"][0]["color"], color);
        assert!(body(&v).ends_with("-# <@1> ・ <t:1:f>"));
        assert!(!body(&v).contains("A-1"));
        assert!(!body(&v).contains("E-1"));
        assert_eq!(v["allowed_mentions"], json!({"parse":[]}));
    }
}

#[test]
fn 長い詳細と取消確認は全ページを辿れ確認は最終ページにだけ置く() {
    let mut r = changed(&input("1201"), ChangeIntent::Cancel);
    let ReceiptKind::Changed { target, .. } = &mut r.kind else {
        panic!("訂正の受領が必要です")
    };
    target.reason = ReasonInput {
        preset: Some(ReasonPreset::Other),
        text: "理由".repeat(100),
    };
    let RecordForm::Expense(mut form) = target.before.input() else {
        panic!("立替が必要です")
    };
    form.title = "😀".repeat(100);
    form.description = "説明".repeat(500);
    form.amount = "9".repeat(100);
    form.participants = vec!["M-1".into(), "M-2".into()];
    target.before = calculate(&RecordForm::Expense(form), &members()).unwrap();
    r.preview = target.before.clone();
    let mut es = vec![];
    for n in 1..=120 {
        es.push(LedgerEvent::of_record(EventSeq::new(n).unwrap(), by(), r.clone()).unwrap());
    }
    let mut page = 0;
    let mut descriptions = String::new();
    loop {
        let v = render_detail(&es, "record1", page).unwrap();
        assert_eq!(validation::validate_message(&v), Ok(()));
        descriptions.push_str(&body(&v));
        let next = v["components"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|r| r["components"].as_array().unwrap())
            .find(|b| b["label"] == "次のページ");
        if next.is_none() {
            break;
        }
        page += 1;
        assert!(page < 30);
    }
    assert!(page > 0);
    assert!(descriptions.ends_with("-# ID: E-1 ・ <@1> ・ 1970/01/01（木）"));
    let c = cancellation(
        &RequestKey::parse("cancel").unwrap(),
        r.change().unwrap().clone(),
        at(),
    )
    .unwrap();
    assert_eq!(
        validation::validate_message(&record::cancel_confirmation(&c).unwrap()),
        Ok(())
    );
    let text = "長い行\n".repeat(3000);
    let first = paged_embed_message(
        "確認",
        &text,
        COLOR_DANGER,
        Some(danger_button("取消", "v1:u:confirm:test")),
        vec![],
        |page| format!("v1:e:preview:test:{page}"),
        0,
    );
    assert_eq!(rows(&first), json!([[["次のページ", 2]]]));
    let last = paged_embed_message(
        "確認",
        &text,
        COLOR_DANGER,
        Some(danger_button("取消", "v1:u:confirm:test")),
        vec![],
        |page| format!("v1:e:preview:test:{page}"),
        99,
    );
    assert_eq!(rows(&last), json!([[["取消", 4]], [["前のページ", 2]]]));
    let middle = paged_embed_message(
        "確認",
        &text,
        COLOR_DANGER,
        Some(danger_button("取消", "v1:u:confirm:test")),
        vec![],
        |page| format!("v1:e:preview:test:{page}"),
        1,
    );
    assert_eq!(
        rows(&middle),
        json!([[["次のページ", 2], ["前のページ", 2]]])
    );
    let buttons = &middle["components"][0]["components"];
    assert_eq!(
        [&buttons[0]["custom_id"], &buttons[1]["custom_id"]],
        ["v1:e:preview:test:2", "v1:e:preview:test:0"]
    );
}
