#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
mod common;
use common::*;
use roomshare_application::record::*;
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::revision::EventSeq;
use roomshare_presentation::discord::validation;
use roomshare_presentation::record as ui;
use serde_json::{json, Value};

fn members() -> Vec<Member> {
    (1..=3).map(|n| member(n, &format!("利用者{n}"))).collect()
}
fn input() -> RecordForm {
    expense(|f| {
        f.title = "日用品".into();
        f.amount = "12345".into();
        f.participants = vec!["M-1".into(), "M-2".into()];
    })
}
fn receipt(before: RecordForm, after: RecordForm, cancel: bool, reason: &str) -> Receipt {
    let intent = if cancel {
        ChangeIntent::Cancel
    } else {
        ChangeIntent::Correct
    };
    let target = Change {
        recurring: None,
        settled: false,
        record: record("expense"),
        no: no(2),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before: calculate(&before, &members()).unwrap(),
        intent,
        reason: ReasonInput {
            preset: cancel.then_some(ReasonPreset::Mistake),
            text: reason.into(),
        },
    };
    let preview = calculate(&after, &members()).unwrap();
    Receipt {
        recurring: None,
        kind: ReceiptKind::Changed {
            delta: change_delta(&target.before, &preview, intent),
            target: Box::new(target),
        },
        confirmation: cid("confirmation"),
        guard: Some(guard("draft", 1)),
        preview,
        at: at(1795161600123),
        delivery: Delivery::Pending,
    }
}
fn settle(r: &mut Receipt) {
    let ReceiptKind::Changed { target, .. } = &mut r.kind else {
        unreachable!()
    };
    target.settled = true;
}
fn text(v: &Value) -> String {
    v.get("embeds")
        .and_then(Value::as_array)
        .filter(|es| !es.is_empty())
        .map(|es| {
            es.iter()
                .map(|e| e["description"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_else(|| v["content"].as_str().unwrap().into())
}

#[test]
fn closed_record_notice_keeps_public_heading_first_and_confirmation_before_commit() {
    for (cancel, expected_kind) in [(false, "訂正"), (true, "取消")] {
        let old = input();
        let mut new = old.clone();
        form_of(&mut new).amount = "12000".into();
        let mut r = receipt(old, new, cancel, "確認した理由");
        settle(&mut r);
        let post = ui::change_post(&r, actor("999")).unwrap();
        validation::validate_message(&post).unwrap();
        assert!(post["embeds"][0]["title"]
            .as_str()
            .unwrap()
            .ends_with("：日用品"));
        assert!(post["embeds"][0]["description"]
            .as_str()
            .unwrap()
            .contains("精算済みの明細です。差額は次回の精算に入ります"));
        let detail = text(&ui::change_event_detail(&r, 0).unwrap());
        let (kind, summary) = detail.split_once("\n\n").unwrap();
        assert_eq!(kind, expected_kind);
        assert!(summary.starts_with("精算済みの明細です"));
    }
}

#[test]
fn 保存から復元した比率訂正の投稿は_負担額と端数の増減と理由を保つ() {
    let old = input();
    let mut new = old.clone();
    form_of(&mut new).split = Some(SplitMethod::Share(ShareSplit::Ratio));
    form_of(&mut new).ratios = [("M-1".into(), "2".into()), ("M-2".into(), "3".into())].into();
    let r = receipt(old, new, false, "なんとなく");
    let r = roomshare_persistence::record::fixtures::ReceiptBody::encode(&r)
        .unwrap()
        .decode()
        .unwrap();
    let post = ui::change_post(&r, actor("999")).unwrap();
    assert_eq!(text(&post),"分け方：均等 → 比率 2:3\n理由：なんとなく\n\n各人の負担\n> 利用者1：6,172¹⁄₂円 → 4,938円\n> 利用者2：6,172¹⁄₂円 → 7,407円\n\n残高の変化\n> 利用者1：＋1,234¹⁄₂円\n> 利用者2：−1,234¹⁄₂円\n\n-# <@999> ・ <t:1795161600:f>");
    assert_eq!(post["allowed_mentions"], json!({"parse":[]}));
}

#[test]
fn amount_payer_and_metadata_corrections_only_show_the_changed_fields_and_people() {
    let old = input();
    let mut new = old.clone();
    form_of(&mut new).amount = "12000".into();
    let body = text(&ui::change_post(&receipt(old.clone(), new, false, ""), actor("1")).unwrap());
    assert!(body.contains("金額：12,345円 → 12,000円"));
    assert!(!body.contains("支払った人："));
    assert!(!body.contains("分け方："));
    assert!(!body.contains("理由："));
    let mut new = old.clone();
    form_of(&mut new).payer = "M-3".into();
    let body = text(&ui::change_post(&receipt(old.clone(), new, false, ""), actor("1")).unwrap());
    assert!(body.contains("支払った人：利用者1 → 利用者3"));
    assert!(!body.contains("各人の負担"));
    assert!(body.contains("> 利用者1：−12,345円"));
    assert!(body.contains("> 利用者3：＋12,345円"));
    assert!(!body.contains("> 利用者2"));
    for description_only in [false, true] {
        let mut new = old.clone();
        if description_only {
            form_of(&mut new).description = "説明の全文 @everyone".into();
        } else {
            form_of(&mut new).title = "直した件名".into();
        }
        let post = ui::change_post(&receipt(old.clone(), new, false, ""), actor("1")).unwrap();
        let body = text(&post);
        if description_only {
            assert!(body.contains("説明を変更"));
            assert!(!body.contains("説明の全文"));
        } else {
            assert_eq!(post["embeds"][0]["title"], "訂正：直した件名");
            assert!(body.contains("件名：日用品 → 直した件名"));
        }
        assert!(body.contains("\n\n残高の変化はありません\n\n-#"));
        assert!(!body.contains("各人の負担"));
        assert!(!body.contains("＋0円"));
    }
}

#[test]
fn participant_replacement_uses_zero_for_added_and_removed_people_and_omits_unchanged_burden() {
    let old = input();
    let mut new = old.clone();
    form_of(&mut new).participants = vec!["M-1".into(), "M-3".into()];
    let body = text(&ui::change_post(&receipt(old, new, false, ""), actor("1")).unwrap());
    let burdens = body
        .split("各人の負担\n")
        .nth(1)
        .unwrap()
        .split("\n\n")
        .next()
        .unwrap();
    assert_eq!(
        burdens,
        "> 利用者2：6,172¹⁄₂円 → 0円\n> 利用者3：0円 → 6,172¹⁄₂円"
    );
    assert!(!body.contains("均等 → 均等"));
    assert!(!body.contains("利用者1："));
}

#[test]
fn 取消投稿は取消内容を一行にまとめ理由と各人の残高変化を示す() {
    let mut old = input();
    form_of(&mut old).split = Some(SplitMethod::Share(ShareSplit::Ratio));
    form_of(&mut old).ratios = [("M-1".into(), "2".into()), ("M-2".into(), "3".into())].into();
    let post = ui::change_post(&receipt(old.clone(), old, true, "誤登録"), actor("999")).unwrap();
    assert_eq!(text(&post),"取り消した内容：12,345円／利用者1が支払い\n理由：誤登録\n\n残高の変化\n> 利用者1：−7,407円\n> 利用者2：＋7,407円\n\n-# <@999> ・ <t:1795161600:f>");
}

#[test]
fn 比率の変更は表示名の順に示し件名や理由の数字は桁区切りしない() {
    let mut old = input();
    form_of(&mut old).title = "2026年の日用品".into();
    form_of(&mut old).split = Some(SplitMethod::Share(ShareSplit::Ratio));
    form_of(&mut old).participants.reverse();
    form_of(&mut old).ratios = [("M-1".into(), "2".into()), ("M-2".into(), "3".into())].into();
    let mut new = old.clone();
    form_of(&mut new).ratios.insert("M-1".into(), "3".into());
    form_of(&mut new).ratios.insert("M-2".into(), "2".into());
    let body = text(
        &ui::change_post(
            &receipt(old, new, false, "理由2026"),
            actor("123456789012345678"),
        )
        .unwrap(),
    );
    assert!(body.starts_with("分け方：比率 2:3 → 比率 3:2\n理由：理由2026"));
    assert!(body.contains("-# <@123456789012345678> ・ <t:1795161600:f>"));
    assert!(!body.contains("2,026"));
}

#[test]
fn p05_keeps_all_old_and_new_conditions_with_grouping_quotes_and_exact_burdens() {
    let old = input();
    let mut new = old.clone();
    form_of(&mut new).amount = "12000".into();
    let r = receipt(old, new, false, "入力ミス");
    let body = text(&ui::change_event_detail(&r, 0).unwrap());
    assert!(body.contains("\n\n変更前\n日用品 12,345円\n"));
    assert!(body.contains("\n\n変更後\n日用品 12,000円\n"));
    assert_eq!(body.matches("支払：利用者1").count(), 2);
    assert!(body.contains("> 利用者1：6,172¹⁄₂円"));
    assert!(body.contains("> 利用者1：6,000円"));
    assert!(body.contains("\n\n残高の変化\n> 利用者1：−172¹⁄₂円"));
}
