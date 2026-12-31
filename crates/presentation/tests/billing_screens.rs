#![allow(
    clippy::unwrap_used,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
use roomshare_application::billing::*;
use roomshare_application::draft::ConfirmationId;
use roomshare_application::ids::{ChannelId, GuildId, SessionId};
use roomshare_application::record::{self, Delivery, Receipt, ReceiptKind, RecordForm};
use roomshare_domain::expense::ShareSplit;
use roomshare_domain::{
    ledger::{RecordKey, RecordNo},
    member::DiscordUserId,
    time::Timestamp,
};
use serde_json::{json, Value};

use roomshare_application::record::Member;
use roomshare_domain::{billing::*, expense::ExpenseForm, expense::SplitMethod, MemberId};
use roomshare_presentation::{billing as ui, discord::validation::validate_message, discord::*};

fn members() -> Vec<Member> {
    vec![Member::new(
        MemberId::parse("M-1").unwrap(),
        roomshare_domain::member::DisplayName::parse("なつ").unwrap(),
        None,
        roomshare_domain::member::Participation::Active,
    )]
}
fn rule(no: u64) -> BillingRule {
    BillingRule {
        no: BillingRuleNo::new(no).unwrap(),
        terms: BillingInput {
            kind: BillingKind::Variable,
            expense: ExpenseForm {
                title: "電気代".into(),
                payer: "M-1".into(),
                participants: vec!["M-1".into()],
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..Default::default()
            },
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        }
        .validate(&members())
        .unwrap(),
        ending: None,
    }
}

#[test]
fn 空の一覧は新規作成と会計メニューへの入口を示す() {
    let v = ui::list(&[], 0).unwrap();
    check(&v);
    assert_eq!(
        v,
        json!({"content":"","embeds":[{"title":"定期支払い","description":"定期支払いはまだありません。","color":COLOR_ACCOUNTING}],"components":[
        {"type":1,"components":[{"type":2,"style":1,"label":"新しく作る","custom_id":"v1:b:new"}]},
        {"type":1,"components":[{"type":2,"style":2,"label":"会計メニューに戻る","custom_id":"v1:n:account"}]}
    ],"allowed_mentions":{"parse":[]}})
    );
}
#[test]
fn 一覧は十件区切りで状態とidを省き選択メニューを使う() {
    for (count, title) in [
        (10, "定期支払い（1/1ページ）"),
        (11, "定期支払い（1/2ページ）"),
    ] {
        let rows = (1..=count).map(|n| (rule(n), None)).collect::<Vec<_>>();
        let v = ui::list(&rows, 0).unwrap();
        check(&v);
        assert_eq!(v["embeds"][0]["color"], COLOR_ACCOUNTING);
        assert_eq!(v["embeds"][0]["title"], title);
        let description = v["embeds"][0]["description"].as_str().unwrap();
        assert!(!description.contains("有効"));
        assert!(!description.contains("R-"));
        assert_eq!(description.lines().count(), 10);
        assert_eq!(
            v["components"][0]["components"][0]["custom_id"],
            "v1:b:list:pick"
        );
        assert_eq!(
            v["components"][0]["components"][0]["options"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
    }
}

fn body(v: &Value) -> String {
    v["embeds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["description"].as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("")
}
fn components(v: &Value) -> Vec<&Value> {
    v["components"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["components"].as_array().unwrap())
        .collect()
}
fn check(v: &Value) {
    validate_message(v).unwrap();
    assert!(v["components"].as_array().unwrap().len() <= 5);
    for c in v.to_string().chars() {
        assert!(!('\u{1f300}'..='\u{1faff}').contains(&c), "{c}");
        assert!(
            !('\u{2600}'..='\u{27bf}').contains(&c) || ['✅', '⚠', '❌'].contains(&c),
            "{c}"
        );
    }
    for c in components(v).into_iter().filter(|c| c["type"] == 2) {
        assert!(!c["label"].as_str().unwrap().contains('✅'));
    }
}
fn input(kind: BillingKind) -> BillingInput {
    BillingInput {
        kind,
        expense: ExpenseForm {
            amount: "1000".into(),
            ..rule(1).terms.form()
        },
        interval: "1".into(),
        first_month: "2026-11".into(),
        first_run: "2026-11-25".into(),
    }
}
fn session(stage: BillingStage) -> BillingSession {
    BillingSession {
        id: SessionId::from_bytes([1; 16]),
        guild: GuildId::parse("1").unwrap(),
        actor: DiscordUserId::parse("1").unwrap(),
        channel: ChannelId::parse("1").unwrap(),
        expires: Timestamp::from_unix_millis(1795597200000).unwrap(),
        guard: None,
        input: input(BillingKind::Fixed),
        members: members(),
        stage,
        roster_version: 0,
    }
}
fn month(offset: u32) -> BillingMonth {
    BillingMonth::parse("2026-11")
        .unwrap()
        .advance(offset)
        .unwrap()
}
fn receipt(n: u64) -> Receipt {
    Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse(&format!("record{n}")).unwrap(),
            no: Some(RecordNo::new(n).unwrap()),
        },
        confirmation: ConfirmationId::restore("confirmation").unwrap(),
        guard: None,
        preview: record::calculate(
            &RecordForm::Expense(input(BillingKind::Fixed).expense),
            &members(),
        )
        .unwrap(),
        at: session(BillingStage::Confirm).expires,
        delivery: Delivery::Sent,
    }
}
#[test]
fn 終了済み一覧は固定額と状態を一行で示し選択肢の長い件名を安全に縮める() {
    let mut r = rule(1);
    let mut i = input(BillingKind::Fixed);
    i.expense.title = "𠮷".repeat(100);
    r.terms = i.validate(&members()).unwrap();
    r.ending = Some(month(0));
    let v = ui::list(&[(r, None)], 0).unwrap();
    check(&v);
    assert!(body(&v).contains("（終了済み）・1,000円・次の予定なし"));
    let select = &v["components"][0]["components"][0];
    assert_eq!(select["placeholder"], "詳しく見る定期支払いを選ぶ");
    assert_eq!(select["options"][0]["description"], "固定型・1,000円");
    assert!(
        select["options"][0]["label"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .count()
            <= 100
    );
    assert!(select["options"][0]["label"]
        .as_str()
        .unwrap()
        .ends_with("…（終了済み）"));
}
#[test]
fn 一覧の二ページ目と範囲外指定は十一件目と補正したページを示す() {
    let rows = (1..=11).map(|n| (rule(n), None)).collect::<Vec<_>>();
    for page in [1, usize::MAX] {
        let v = ui::list(&rows, page).unwrap();
        check(&v);
        assert_eq!(v["embeds"][0]["title"], "定期支払い（2/2ページ）");
        assert_eq!(
            v["components"][0]["components"][0]["options"],
            json!([{"label":"電気代","description":"変動・1か月ごと","value":"v1:b:detail:11"}])
        );
        assert_eq!(
            v["components"][2]["components"][0]["custom_id"],
            "v1:b:list:0"
        );
    }
}
#[test]
fn 詳細は十五件を一つの選択欄にまとめ主操作と終了と戻るを分ける() {
    let r = rule(1);
    let waiting = (0..5)
        .map(|n| (month(n), OccurrenceState::Pending))
        .collect::<Vec<_>>();
    let recent = (5..15)
        .map(|n| (month(n), receipt(u64::from(n)), OccurrenceState::Registered))
        .collect::<Vec<_>>();
    let v = ui::detail(&r, None, &recent, &waiting, Delivery::Sent, 0).unwrap();
    check(&v);
    assert_eq!(v["embeds"][0]["title"], "電気代");
    assert!(body(&v).ends_with("-# ID: R-1"));
    let select = &v["components"][0]["components"][0];
    assert_eq!(select["custom_id"], "v1:b:detail:pick");
    assert_eq!(select["placeholder"], "請求回・明細を選ぶ");
    let options = select["options"].as_array().unwrap();
    assert_eq!(options.len(), 15);
    for o in options {
        assert!(!o.to_string().contains("<t:"));
        assert!(!o.to_string().contains("<@"));
        assert!(!o.to_string().contains("R-"));
        assert!(!o.to_string().contains("E-"));
    }
    assert_eq!(v["components"][1]["components"][0]["style"], 1);
    assert_eq!(v["components"][2]["components"][0]["style"], 4);
    assert_eq!(
        v["components"][3]["components"][0]["label"],
        "定期支払いに戻る"
    );
}
#[test]
fn 詳細の重複した請求回と明細は選択肢で一度だけ示す() {
    let r = rule(1);
    let recent = vec![(month(0), receipt(1), OccurrenceState::Registered); 2];
    let waiting = vec![(month(1), OccurrenceState::Pending); 2];
    let v = ui::detail(&r, None, &recent, &waiting, Delivery::Pending, 0).unwrap();
    check(&v);
    assert_eq!(
        v["components"][0]["components"][0]["options"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
#[test]
fn 終了済み詳細は灰色で終了ボタンを出さない() {
    let mut r = rule(1);
    r.ending = Some(month(0));
    let v = ui::detail(&r, None, &[], &[], Delivery::Sent, 0).unwrap();
    check(&v);
    assert_eq!(v["embeds"][0]["title"], "電気代（終了済み）");
    assert_eq!(v["embeds"][0]["color"], COLOR_MUTED);
    assert_eq!(
        components(&v)
            .iter()
            .filter(|b| b["label"] == "終了する")
            .count(),
        0
    );
}
#[test]
fn 比率と個別金額には保存済みの表示名を使い同名だけidを添える() {
    for (second, detail_expected, request_expected) in [
        (
            "たろう",
            "> **なつ**　比率 1\n> **たろう**　比率 2",
            "比率 なつ:1、たろう:2",
        ),
        (
            "なつ",
            "> **なつ（M-1）**　比率 1\n> **なつ（M-2）**　比率 2",
            "比率 なつ（M-1）:1、なつ（M-2）:2",
        ),
    ] {
        let mut people = members();
        people.push(Member::new(
            MemberId::parse("M-2").unwrap(),
            roomshare_domain::member::DisplayName::parse(second).unwrap(),
            None,
            roomshare_domain::member::Participation::Active,
        ));
        let mut i = input(BillingKind::Variable);
        i.expense.split = Some(SplitMethod::Share(ShareSplit::Ratio));
        i.expense.participants.push("M-2".into());
        i.expense.ratios = [("M-1".into(), "1".into()), ("M-2".into(), "2".into())].into();
        let r = BillingRule {
            terms: i.validate(&people).unwrap(),
            ..rule(1)
        };
        let v = ui::detail(&r, None, &[], &[], Delivery::Sent, 0).unwrap();
        check(&v);
        assert!(body(&v).contains(detail_expected), "{}", body(&v));
        let request = ui::request(&r, r.occurrence(month(0)).unwrap(), &people).unwrap();
        check(&request);
        assert!(body(&request).contains(request_expected));
    }

    // 固定型の個別金額は引き続き設定・表示できる。
    let mut people = members();
    people.push(Member::new(
        MemberId::parse("M-2").unwrap(),
        roomshare_domain::member::DisplayName::parse("たろう").unwrap(),
        None,
        roomshare_domain::member::Participation::Active,
    ));
    let mut fixed = input(BillingKind::Fixed);
    fixed.expense.split = Some(SplitMethod::Amounts);
    fixed.expense.participants.push("M-2".into());
    fixed.expense.amounts = [("M-1".into(), "400".into()), ("M-2".into(), "600".into())].into();
    let fixed_rule = BillingRule {
        terms: fixed.validate(&people).unwrap(),
        ..rule(1)
    };
    let detail = ui::detail(&fixed_rule, None, &[], &[], Delivery::Sent, 0).unwrap();
    check(&detail);
    assert!(body(&detail).contains("> **なつ**　400円（**＋600円**）"));
    assert!(body(&detail).contains("> **たろう**　600円（**−600円**）"));

    // 変動型の個別金額は検証で拒む。
    let mut variable = input(BillingKind::Variable);
    variable.expense.split = Some(SplitMethod::Amounts);
    variable.expense.participants.push("M-2".into());
    variable.expense.amounts = [("M-1".into(), "400".into()), ("M-2".into(), "600".into())].into();
    assert!(variable.validate(&people).is_err());
}

#[test]
fn 変動型の分担モーダルは均等と比率だけを選択肢に出し個別金額の送信を拒む() {
    let mut variable = session(BillingStage::People);
    variable.input = input(BillingKind::Variable);
    let modal = ui::modal(&variable).unwrap();
    let split = modal["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["component"]["custom_id"] == "split")
        .unwrap();
    let values = split["component"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["value"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values, vec!["equal", "ratio"]);

    let tampered = json!({
        "components": [
            {"type": 18, "component": {"type": 3, "custom_id": "payer", "values": ["M-1"]}},
            {"type": 18, "component": {"type": 22, "custom_id": "participants", "values": ["M-1"]}},
            {"type": 18, "component": {"type": 3, "custom_id": "split", "values": ["amounts"]}}
        ]
    });
    assert!(ui::parse_people(&variable, &tampered).is_err());

    let fixed = session(BillingStage::People);
    let fixed_modal = ui::modal(&fixed).unwrap();
    let fixed_split = fixed_modal["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["component"]["custom_id"] == "split")
        .unwrap();
    let fixed_values = fixed_split["component"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["value"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(fixed_values, vec!["equal", "ratio", "amounts"]);
}

#[test]
fn 変動型の個別金額の拒否は均等か比率を選ぶように案内する() {
    use roomshare_application::error::AppError;
    use roomshare_presentation::error::Text;

    assert_eq!(
        AppError::from(VariableSplitError::Amounts).text(),
        "変動型の定期設定の配分は均等か比率を選んでください。"
    );
}
#[test]
fn 請求回一覧は五件区切りの総ページ数と対象月選択と末尾idを示す() {
    for (total, page, count, title) in [
        (0, 0, 0, "電気代の請求回"),
        (5, 0, 5, "電気代の請求回（1/1ページ）"),
        (6, 0, 5, "電気代の請求回（1/2ページ）"),
        (6, 1, 1, "電気代の請求回（2/2ページ）"),
    ] {
        let r = rule(1);
        let rows = (0..count)
            .map(|n| (r.occurrence(month(n)).unwrap(), OccurrenceState::Pending))
            .collect::<Vec<_>>();
        let v = ui::occurrences(r.no, "電気代", &rows, total, page).unwrap();
        check(&v);
        assert_eq!(v["embeds"][0]["title"], title);
        assert!(body(&v).ends_with("-# ID: R-1"));
        assert_eq!(body(&v).matches("R-1").count(), 1);
        assert_eq!(
            components(&v)
                .into_iter()
                .filter(|c| c["type"] == 3)
                .flat_map(|c| c["options"].as_array().unwrap())
                .count(),
            usize::try_from(count).unwrap()
        );
    }
}
#[test]
fn 請求回詳細は状態色を変え終了境界後の登録を出さず請求なしは残す() {
    for (state, color, labels) in [
        (
            OccurrenceState::Pending,
            COLOR_ACCOUNTING,
            vec!["今回は請求なし", "定期支払いに戻る"],
        ),
        (
            OccurrenceState::Registered,
            COLOR_SUCCESS,
            vec!["定期支払いに戻る"],
        ),
        (
            OccurrenceState::NoCharge,
            COLOR_MUTED,
            vec!["定期支払いに戻る"],
        ),
        (
            OccurrenceState::Cancelled,
            COLOR_DANGER,
            vec!["今回は請求なし", "定期支払いに戻る"],
        ),
    ] {
        let mut r = rule(1);
        r.ending = Some(month(0));
        let o = r.occurrence(month(1)).unwrap();
        let v = ui::occurrence_detail(&r, o, state, None, 0).unwrap();
        check(&v);
        assert_eq!(v["embeds"][0]["title"], "電気代（2026年12月分）");
        assert_eq!(v["embeds"][0]["color"], color);
        assert!(body(&v).ends_with("-# ID: R-1"));
        assert!(body(&v).contains("2026年11月分までで終了"));
        assert_eq!(
            components(&v)
                .iter()
                .map(|b| b["label"].as_str().unwrap())
                .collect::<Vec<_>>(),
            labels
        );
    }
}
#[test]
fn 作成確認は初回が前月以前なら過ぎた回の件数と対象月と固定型の合計額を示す() {
    // 初回 2026-11-25 18:00、毎月。JST の時刻で確かめる。
    let jst = |date: &str| {
        let first_run = FirstRunDate::parse(date).unwrap();
        BillingSchedule {
            first_run,
            ..session(BillingStage::Confirm).input.schedule().unwrap()
        }
        .occurrence(month(0))
        .unwrap()
        .at
    };
    let fixed = BillingKind::Fixed;
    for (kind, now, warning) in [
        (fixed, "2026-11-30", None),
        (fixed, "2026-12-01", Some("⚠️ 予定日時を過ぎた回が1件あります（2026年11月分）。作成するとすぐ、立替1件・合計1,200円を自動登録します。")),
        (fixed, "2027-01-25", Some("⚠️ 予定日時を過ぎた回が3件あります（2026年11月分から2027年1月分まで）。作成するとすぐ、立替3件・合計3,600円を自動登録します。")),
        (BillingKind::Variable, "2026-11-30", None),
        (BillingKind::Variable, "2026-12-25", Some("⚠️ 予定日時を過ぎた回が2件あります（2026年11月分から2026年12月分まで）。作成するとすぐ、登録依頼を投稿します。")),
    ] {
        let mut s = session(BillingStage::Confirm);
        s.input.kind = kind;
        s.input.expense.amount = "1200".into();
        let v = ui::confirmation(&s, jst(now)).unwrap();
        check(&v);
        assert_eq!(
            body(&v).lines().find(|l| l.starts_with("⚠️")),
            warning,
            "{now}"
        );
    }
}
#[test]
fn 作成確認は黄で緑確定と灰修正と赤破棄を別行にする() {
    let s = session(BillingStage::Confirm);
    let v = ui::confirmation(&s, s.expires).unwrap();
    check(&v);
    assert_eq!(v["embeds"][0]["title"], "定期支払いの作成確認");
    assert_eq!(v["embeds"][0]["color"], COLOR_CONFIRM);
    assert_eq!(
        v["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["components"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["style"].as_u64().unwrap())
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![3], vec![2, 2], vec![4]]
    );
    assert!(!body(&v).contains("R-"));
}
#[test]
fn 終了確認は赤で境界後の件数と対象月と不可逆の注意を示す() {
    let v = ui::end_confirmation(
        &session(BillingStage::EndConfirm(
            BillingRuleNo::new(1).unwrap(),
            month(0),
        )),
        &[month(1)],
        0,
    )
    .unwrap();
    check(&v);
    assert_eq!(v["embeds"][0]["color"], COLOR_DANGER);
    assert_eq!(v["embeds"][0]["title"], "⚠️ 定期支払いの終了確認");
    assert!(body(&v).contains("1件（2026-12）"));
    assert!(body(&v).contains("変更・一時停止・再開・終了のやり直しができません"));
    assert!(body(&v).ends_with("-# ID: R-1"));
    assert_eq!(v["components"][0]["components"][0]["style"], 4);
    assert_eq!(v["components"][1]["components"][0]["style"], 2);
}
#[test]
fn 請求なし確認は黄で赤確定と入口別の戻りを分ける() {
    let r = rule(1);
    let o = r.occurrence(month(0)).unwrap();
    for (detail, label, route) in [
        (true, "請求回に戻る", "v1:b:occurrence:1:2026-11"),
        (false, "やめる", "v1:b:quit"),
    ] {
        let v = ui::skip_confirmation(&r, o, &SessionId::from_bytes([1; 16]), detail).unwrap();
        check(&v);
        assert_eq!(v["embeds"][0]["title"], "⚠️ 請求なしの確認");
        assert_eq!(v["embeds"][0]["color"], COLOR_CONFIRM);
        assert_eq!(
            v["components"][0]["components"][0]["custom_id"],
            format!("v1:b:skipconfirm:{}", SessionId::from_bytes([1; 16]))
        );
        assert_eq!(v["components"][0]["components"][0]["style"], 4);
        assert_eq!(v["components"][1]["components"][0]["label"], label);
        assert_eq!(v["components"][1]["components"][0]["custom_id"], route);
        assert!(body(&v).contains("立替も残高の変更もありません"));
        assert!(body(&v).ends_with("-# ID: R-1"));
    }
}
#[test]
fn 全準備画面と公開投稿と解決結果は通知先と表示の契約を満たす() {
    let r = rule(1);
    let o = r.occurrence(month(0)).unwrap();
    for v in [
        ui::choose_kind(),
        ui::ready(&session(BillingStage::Schedule)),
        ui::created(&r).unwrap(),
        ui::resolved_request(&r, o, false, "金額：1,000円").unwrap(),
        ui::resolved_request(&r, o, true, "請求なし").unwrap(),
        problem("入力を確認してください"),
    ] {
        check(&v);
        assert_eq!(v["allowed_mentions"], json!({"parse":[]}));
        assert!(!v.to_string().contains("R-1"));
    }
    for (skipped, title, color) in [
        (false, "✅ 電気代（2026年11月分）", COLOR_SUCCESS),
        (true, "電気代（2026年11月分）", COLOR_MUTED),
    ] {
        let v = ui::resolved_request(&r, o, skipped, "結果").unwrap();
        assert_eq!(v["embeds"][0]["title"], title);
        assert_eq!(v["embeds"][0]["color"], color);
        assert_eq!(v["content"], "");
        assert_eq!(v["components"], json!([]));
    }
}
#[test]
fn 定期モーダルは全入力段階で検証を通り金額と予定に入力例がある() {
    for (stage, examples) in [
        (
            BillingStage::Schedule,
            vec![
                ("amount", "例：12000"),
                ("interval", "例：1"),
                ("first_month", "例：2026-11"),
                ("first_run", "例：2026-11-25"),
            ],
        ),
        (BillingStage::People, vec![("amount", "例：1200")]),
        (BillingStage::Ratio, vec![("share0", "例：1")]),
        (BillingStage::Amounts, vec![("share0", "例：1200")]),
        (
            BillingStage::End(BillingRuleNo::new(1).unwrap()),
            vec![("last_month", "例：2026-11")],
        ),
    ] {
        let v = ui::modal(&session(stage)).unwrap();
        roomshare_presentation::discord::validation::validate_modal(&v).unwrap();
        for (id, example) in examples {
            let c = &v["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["component"]["custom_id"] == id)
                .unwrap()["component"];
            assert_eq!(c["placeholder"], example);
            assert!(c["placeholder"].as_str().unwrap().encode_utf16().count() <= 100);
        }
    }
    let s = ui::shared_session(&session(BillingStage::People));
    let v = ui::amount_modal(&record::FormSession {
        input: RecordForm::Recurring(
            rule(1).occurrence(month(0)).unwrap(),
            input(BillingKind::Fixed).expense,
        ),
        ..s
    })
    .unwrap();
    roomshare_presentation::discord::validation::validate_modal(&v).unwrap();
    assert_eq!(v["components"][0]["component"]["placeholder"], "例：12000");
}
#[test]
fn 立替と残高調整の金額欄は例を示し長過ぎる例は検証で拒む() {
    let s = ui::shared_session(&session(BillingStage::People));
    let adjustment = RecordForm::Adjustment(record::AdjustmentDraft {
        form: roomshare_domain::adjustment::AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "1000".into(),
            reason: "調整".into(),
        },
        reference: None,
    });
    for input in [s.input.clone(), adjustment] {
        let v = roomshare_presentation::record::modal(&record::FormSession { input, ..s.clone() })
            .unwrap();
        roomshare_presentation::discord::validation::validate_modal(&v).unwrap();
        assert_eq!(
            v["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["component"]["custom_id"] == "amount")
                .unwrap()["component"]["placeholder"],
            "例：1200"
        );
    }
    let mut v = roomshare_presentation::record::modal(&s).unwrap();
    v["components"][1]["component"]["placeholder"] = json!("a".repeat(101));
    assert!(roomshare_presentation::discord::validation::validate_modal(&v).is_err());
}

#[test]
fn 長い詳細と確認も表示ページを往復でき五行以内で末尾idを保つ() {
    let mut s = session(BillingStage::Confirm);
    s.members = (1..=25)
        .map(|n| {
            Member::new(
                MemberId::parse(&format!("M-{n}")).unwrap(),
                roomshare_domain::member::DisplayName::parse(
                    &(format!("{}{:02}", "𠮷".repeat(30), n)),
                )
                .unwrap(),
                None,
                roomshare_domain::member::Participation::Active,
            )
        })
        .collect();
    s.input.expense.amount = "9".repeat(100);
    s.input.expense.participants = s
        .members
        .iter()
        .map(|m| m.id().as_str().to_owned())
        .collect();
    let r = BillingRule {
        terms: s.input.validate(&s.members).unwrap(),
        ..rule(1)
    };
    let first = ui::detail(&r, None, &[], &[], Delivery::Pending, 0).unwrap();
    check(&first);
    assert!(body(&first).ends_with("-# ID: R-1"));
    let next = components(&first)
        .into_iter()
        .find(|b| b["label"] == "次のページ")
        .unwrap();
    assert!(next["custom_id"]
        .as_str()
        .unwrap()
        .starts_with("v1:b:detailtext:1:"));
    let last = ui::detail(&r, None, &[], &[], Delivery::Pending, usize::MAX).unwrap();
    check(&last);
    assert!(body(&last).ends_with("-# ID: R-1"));
    assert!(components(&last).iter().any(|b| b["label"] == "前のページ"));
    for page in [0, usize::MAX] {
        let v = ui::confirmation_page(&s, s.expires, page).unwrap();
        check(&v);
        assert!(components(&v)
            .iter()
            .any(|b| b["label"] == "次のページ" || b["label"] == "前のページ"));
    }
}
#[test]
fn 長い終了確認も全ページで境界を照合できる() {
    let s = session(BillingStage::EndConfirm(
        BillingRuleNo::new(1).unwrap(),
        month(0),
    ));
    let after = (1..1000).map(month).collect::<Vec<_>>();
    for page in [0, 1, usize::MAX] {
        let v = ui::end_confirmation(&s, &after, page).unwrap();
        check(&v);
        assert_eq!(v["embeds"][0]["color"], COLOR_DANGER);
        assert!(body(&v).ends_with("-# ID: R-1"));
        assert!(components(&v)
            .iter()
            .any(|b| b["label"] == "次のページ" || b["label"] == "前のページ"));
    }
}
#[test]
fn 選択肢内に日時とメンション構文を持つ件名も生の構文を渡さない() {
    let mut i = input(BillingKind::Fixed);
    i.expense.title = "水道 <@123> <t:123:f>".into();
    let r = BillingRule {
        terms: i.validate(&members()).unwrap(),
        ..rule(1)
    };
    let next = r.terms.schedule().occurrence(month(0)).unwrap();
    let v = ui::list(&[(r, Some(next))], 0).unwrap();
    check(&v);
    let select = &v["components"][0]["components"][0];
    assert!(!select.to_string().contains("<@"));
    assert!(!select.to_string().contains("<t:"));
    assert_eq!(select["options"][0]["label"], "水道 ＜@123＞ ＜t:123:f＞");
}

#[test]
fn 境界内の請求回は青い登録と灰色の明細と別行の赤い請求なしを示す() {
    let r = rule(1);
    let v = ui::occurrence_detail(
        &r,
        r.occurrence(month(0)).unwrap(),
        OccurrenceState::Pending,
        Some(&RecordKey::parse("record").unwrap()),
        0,
    )
    .unwrap();
    check(&v);
    assert_eq!(
        v["components"],
        json!([
            {"type":1,"components":[{"type":2,"style":1,"label":"金額を登録","custom_id":"v1:b:register:1:2026-11"},{"type":2,"style":2,"label":"詳細","custom_id":"v1:e:detail:record"}]},
            {"type":1,"components":[{"type":2,"style":4,"label":"今回は請求なし","custom_id":"v1:b:skipdetail:1:2026-11"}]},
            {"type":1,"components":[{"type":2,"style":2,"label":"定期支払いに戻る","custom_id":"v1:b:detail:1"}]}
        ])
    );
}
#[test]
fn 複数月の依頼は対象範囲を示し通知を本文の支払者だけに許す() {
    let mut i = input(BillingKind::Variable);
    i.interval = "2".into();
    let mut people = members();
    people[0] = Member::new(
        people[0].id().clone(),
        people[0].name().clone(),
        DiscordUserId::parse("123"),
        people[0].participation(),
    );
    let r = BillingRule {
        terms: i.validate(&people).unwrap(),
        ..rule(1)
    };
    let v = ui::request(&r, r.occurrence(month(0)).unwrap(), &people).unwrap();
    validate_message(&v).unwrap();
    assert_eq!(
        v,
        json!({"content":"<@123>","embeds":[{"title":"金額の登録をお願いします：電気代","description":"対象：2026年11〜12月分\n支払った人：なつ\n負担する人：なつ\n分け方：均等","color":COLOR_ACCOUNTING}],"allowed_mentions":{"parse":[],"users":["123"]},"components":[{"type":1,"components":[{"type":2,"style":1,"label":"金額を登録","custom_id":"v1:b:register:1:2026-11"},{"type":2,"style":2,"label":"今回は請求なし","custom_id":"v1:b:skip:1:2026-11"}]}]})
    );
}

#[test]
fn 保存された件名に改行があっても一覧の一件は一行に収まる() {
    let mut i = input(BillingKind::Fixed);
    i.expense.title = "電気\n基本料\r調整".into();
    let r = BillingRule {
        terms: i.validate(&members()).unwrap(),
        ..rule(1)
    };
    let v = ui::list(&[(r, None)], 0).unwrap();
    check(&v);
    assert_eq!(body(&v), "電気 基本料 調整・1,000円・次の予定なし");
    assert_eq!(
        v["components"][0]["components"][0]["options"][0]["label"],
        "電気 基本料 調整"
    );
}

#[test]
fn 定期入力の準備画面は段階ごとに見出しと案内とボタン名とモーダル題名を出し分ける() {
    let fixed_schedule = session(BillingStage::Schedule);
    let v1 = ui::ready(&fixed_schedule);
    check(&v1);
    assert_eq!(
        v1["content"],
        "**定期支払い（固定型） — 1/2 予定の入力**\n件名・金額・周期と初回予定を入力してください。"
    );
    assert_eq!(v1["components"][0]["components"][0]["label"], "予定を入力");
    assert_eq!(
        ui::modal(&fixed_schedule).unwrap()["title"],
        "定期支払い：予定の入力"
    );

    let fixed_people = session(BillingStage::People);
    let v2 = ui::ready(&fixed_people);
    check(&v2);
    assert_eq!(
        v2["content"],
        "**定期支払い（固定型） — 2/2 分担の入力**\n予定を受け付けました。次に支払った人と分担を入力してください。\n電気代　1,000円 ／ 1か月ごと・初回 2026年11月分（2026/11/25（水））"
    );
    assert_eq!(v2["components"][0]["components"][0]["label"], "分担を入力");
    assert_eq!(
        ui::modal(&fixed_people).unwrap()["title"],
        "定期支払い：分担の入力"
    );

    let mut variable_people = session(BillingStage::People);
    variable_people.input = input(BillingKind::Variable);
    let v2_var = ui::ready(&variable_people);
    check(&v2_var);
    assert_eq!(
        v2_var["content"],
        "**定期支払い（変動型） — 2/2 分担の入力**\n予定を受け付けました。次に支払った人と分担を入力してください。\n電気代（変動） ／ 1か月ごと・初回 2026年11月分（2026/11/25（水））"
    );

    let ratio = session(BillingStage::Ratio);
    let v3 = ui::ready(&ratio);
    check(&v3);
    assert_eq!(v3["components"][0]["components"][0]["label"], "比率を入力");
    assert_eq!(ui::modal(&ratio).unwrap()["title"], "比率を入力");

    let amounts = session(BillingStage::Amounts);
    let v4 = ui::ready(&amounts);
    check(&v4);
    assert_eq!(
        v4["components"][0]["components"][0]["label"],
        "個別金額を入力"
    );
    assert_eq!(ui::modal(&amounts).unwrap()["title"], "個別金額を入力");

    let end = session(BillingStage::End(BillingRuleNo::new(1).unwrap()));
    let v5 = ui::ready(&end);
    check(&v5);
    assert_eq!(
        v5["content"],
        "**定期支払いの終了 — 終了月の入力**\n最後に扱う対象開始月を入力してください。\n電気代"
    );
    assert_eq!(
        v5["components"][0]["components"][0]["label"],
        "終了月を入力"
    );
    assert_eq!(v5["components"][1]["components"][0]["label"], "詳細に戻る");
    assert_eq!(
        v5["components"][1]["components"][0]["custom_id"],
        "v1:b:detail:1"
    );
    assert_eq!(ui::modal(&end).unwrap()["title"], "定期支払いの終了");
}

#[test]
fn 作成確認と公開カードは固定型と変動型で骨格を揃え日本語固定日付で示す() {
    let mut people = members();
    people.push(Member::new(
        MemberId::parse("M-2").unwrap(),
        roomshare_domain::member::DisplayName::parse("かも").unwrap(),
        None,
        roomshare_domain::member::Participation::Active,
    ));

    let mut fixed_session = session(BillingStage::Confirm);
    fixed_session.members = people.clone();
    fixed_session.input.expense.title = "家賃".into();
    fixed_session.input.expense.amount = "12".into();
    fixed_session.input.expense.participants = vec!["M-1".into(), "M-2".into()];

    let fixed_confirm = ui::confirmation(&fixed_session, fixed_session.expires).unwrap();
    check(&fixed_confirm);
    assert_eq!(
        fixed_confirm["embeds"][0]["description"],
        "### 家賃　12円\n支払：なつ\n\n> **なつ**　6円（**＋6円**）\n> **かも**　6円（**−6円**）\n\n**今後の予定**（固定型・1か月ごと・JST 18:00）\n・2026年11月分 → 2026/11/25（水）\n・2026年12月分 → 2026/12/25（金）\n・2027年1月分 → 2027/01/25（月）\n\n-# 別の定期設定とは別系列です。同じ費用・対象月の重なりを確認してください。"
    );

    let mut variable_session = fixed_session.clone();
    variable_session.input.kind = BillingKind::Variable;
    variable_session.input.expense.title = "電気代".into();
    variable_session.input.expense.amount.clear();

    let variable_confirm = ui::confirmation(&variable_session, variable_session.expires).unwrap();
    check(&variable_confirm);
    assert_eq!(
        variable_confirm["embeds"][0]["description"],
        "### 電気代（変動）\n支払：なつ\n\n> **なつ**　均等\n> **かも**　均等\n\n**今後の予定**（変動型・1か月ごと・JST 18:00）\n・2026年11月分 → 2026/11/25（水）\n・2026年12月分 → 2026/12/25（金）\n・2027年1月分 → 2027/01/25（月）\n\n-# 別の定期設定とは別系列です。同じ費用・対象月の重なりを確認してください。"
    );

    let fixed_rule = BillingRule {
        no: BillingRuleNo::new(1).unwrap(),
        terms: fixed_session.input.validate(&people).unwrap(),
        ending: None,
    };
    let fixed_card = ui::created(&fixed_rule).unwrap();
    check(&fixed_card);
    assert_eq!(fixed_card["embeds"][0]["title"], "定期支払い：家賃　12円");
    assert_eq!(
        fixed_card["embeds"][0]["description"],
        "支払：なつ\n\n> **なつ**　6円（**＋6円**）\n> **かも**　6円（**−6円**）\n\n固定型・1か月ごと\n初回：2026年11月分（2026/11/25（水） 18:00 JST）"
    );

    let variable_rule = BillingRule {
        no: BillingRuleNo::new(2).unwrap(),
        terms: variable_session.input.validate(&people).unwrap(),
        ending: None,
    };
    let variable_card = ui::created(&variable_rule).unwrap();
    check(&variable_card);
    assert_eq!(
        variable_card["embeds"][0]["title"],
        "定期支払い：電気代（変動）"
    );
    assert_eq!(
        variable_card["embeds"][0]["description"],
        "支払：なつ\n\n> **なつ**　均等\n> **かも**　均等\n\n変動型・1か月ごと\n初回：2026年11月分（2026/11/25（水） 18:00 JST）"
    );
}

#[test]
fn 定期支払いの終了公開投稿は固定型と変動型で期間と操作者と日本時間の日時を灰色カードで示す() {
    let mut fixed_input = input(BillingKind::Fixed);
    fixed_input.expense.title = "家賃".into();
    let fixed_rule = BillingRule {
        no: BillingRuleNo::new(1).unwrap(),
        terms: fixed_input.validate(&members()).unwrap(),
        ending: Some(month(1)),
    };
    let fixed_post = BillingEndingPost {
        rule: BillingRuleNo::new(1).unwrap(),
        last_month: month(1),
        actor: DiscordUserId::parse("100000000000000003").unwrap(),
        at: Timestamp::from_unix_millis(1796038200000).unwrap(),
        parent_message_id: None,
    };
    let fixed_card = ui::ended(&fixed_rule, &fixed_post).unwrap();
    check(&fixed_card);
    assert_eq!(fixed_card["embeds"][0]["color"], 0x94A3B8);
    assert_eq!(fixed_card["embeds"][0]["title"], "終了：家賃");
    assert_eq!(
        fixed_card["embeds"][0]["description"],
        "2026年12月分までで終了しました。\n\n-# <@100000000000000003> ・ 2026/11/30（月） 20:30 JST"
    );
    assert_eq!(fixed_card["allowed_mentions"], json!({"parse": []}));
    assert_eq!(
        fixed_card["components"][0]["components"][0]["label"],
        "詳細"
    );
    assert_eq!(
        fixed_card["components"][0]["components"][0]["custom_id"],
        "v1:b:detail:1"
    );

    let mut variable_input = input(BillingKind::Variable);
    variable_input.expense.title = "水道代".into();
    variable_input.expense.amount.clear();
    variable_input.interval = "2".into();
    let variable_rule = BillingRule {
        no: BillingRuleNo::new(2).unwrap(),
        terms: variable_input.validate(&members()).unwrap(),
        ending: Some(month(0)),
    };
    let variable_post = BillingEndingPost {
        rule: BillingRuleNo::new(2).unwrap(),
        last_month: month(0),
        actor: DiscordUserId::parse("100000000000000003").unwrap(),
        at: Timestamp::from_unix_millis(1796038200000).unwrap(),
        parent_message_id: None,
    };
    let variable_card = ui::ended(&variable_rule, &variable_post).unwrap();
    check(&variable_card);
    assert_eq!(variable_card["embeds"][0]["color"], 0x94A3B8);
    assert_eq!(variable_card["embeds"][0]["title"], "終了：水道代");
    assert_eq!(
        variable_card["embeds"][0]["description"],
        "2026年11〜12月分までで終了しました。\n\n-# <@100000000000000003> ・ 2026/11/30（月） 20:30 JST"
    );
    assert_eq!(
        variable_card["components"][0]["components"][0]["custom_id"],
        "v1:b:detail:2"
    );

    // 別の設定番号の終了通知とは組み合わせて描画しない。
    assert!(ui::ended(&fixed_rule, &variable_post).is_err());
}

#[test]
fn 登録依頼の解決結果は桁区切りと登録者と操作時刻を示し通知と操作を消す() {
    use roomshare_application::ledger::LedgerEvent;
    use roomshare_domain::{revision::EventSeq, Actor};
    let r = rule(1);
    let o = r.occurrence(month(0)).unwrap();
    for (amount, by, description) in [
        (
            "999",
            Actor::Member(DiscordUserId::parse("1001").unwrap()),
            "金額：999円\n登録した人：<@1001>\n日時：<t:1:f>",
        ),
        (
            "1000",
            Actor::Member(DiscordUserId::parse("1001").unwrap()),
            "金額：1,000円\n登録した人：<@1001>\n日時：<t:1:f>",
        ),
        (
            "1000000",
            Actor::Recurring,
            "金額：1,000,000円\n登録した人：自動登録\n日時：<t:1:f>",
        ),
    ] {
        let mut receipt = receipt(1);
        let mut form = input(BillingKind::Fixed).expense;
        form.amount = amount.into();
        receipt.preview = record::calculate(&RecordForm::Expense(form), &members()).unwrap();
        receipt.at = Timestamp::from_unix_millis(1999).unwrap();
        let event = LedgerEvent::of_record(EventSeq::new(1).unwrap(), by, receipt).unwrap();
        assert_eq!(
            ui::request_result(&r, o, ui::RequestResolution::Registered(&event)),
            Ok(json!({
                "content":"","embeds":[{"title":"✅ 電気代（2026年11月分）","description":description,"color":0x22C55E}],
                "components":[],"allowed_mentions":{"parse":[]}
            }))
        );
    }
}

#[test]
fn 請求なしの依頼結果は操作者と当時の時刻を示し通知と操作を消す() {
    let r = rule(1);
    let o = r.occurrence(month(0)).unwrap();
    let skip = BillingSkip {
        after: None,
        order: 1,
        occurrence: o,
        title: "電気代".into(),
        actor: DiscordUserId::parse("1001").unwrap(),
        at: Timestamp::from_unix_millis(1999).unwrap(),
    };
    assert_eq!(
        ui::request_result(&r, o, ui::RequestResolution::Skipped(&skip)),
        Ok(json!({
            "content":"","embeds":[{"title":"電気代（2026年11月分）","description":"今回は請求なし（<@1001> <t:1:f>）","color":0x94A3B8}],
            "components":[],"allowed_mentions":{"parse":[]}
        }))
    );
}

#[test]
fn 立替ではない受領を登録依頼の金額として表示しない() {
    use roomshare_application::ledger::LedgerEvent;
    use roomshare_domain::{adjustment::AdjustmentForm, revision::EventSeq};
    let r = rule(1);
    let o = r.occurrence(month(0)).unwrap();
    let people = vec![
        members().remove(0),
        Member::new(
            MemberId::parse("M-2").unwrap(),
            roomshare_domain::member::DisplayName::parse("ゆき").unwrap(),
            None,
            roomshare_domain::member::Participation::Active,
        ),
    ];
    let mut receipt = receipt(1);
    receipt.preview = record::calculate(
        &RecordForm::Adjustment(record::AdjustmentDraft {
            form: AdjustmentForm {
                increase: "M-1".into(),
                decrease: "M-2".into(),
                amount: "1000".into(),
                reason: "訂正".into(),
            },
            reference: None,
        }),
        &people,
    )
    .unwrap();
    let event = LedgerEvent::of_record(
        EventSeq::new(1).unwrap(),
        DiscordUserId::parse("1001").unwrap(),
        receipt,
    )
    .unwrap();
    assert_eq!(
        ui::request_result(&r, o, ui::RequestResolution::Registered(&event)),
        Err(roomshare_presentation::error::Problem::Ui(
            "下書きが変更・終了したか、期限が切れています。"
        ))
    );
}
