#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
mod common;
use roomshare_application::ids::{ChannelId, ConfirmationId, GuildId, RequestKey, SessionId};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::query::HistoryPage;
use roomshare_application::record::*;
use roomshare_dialogue::draft::{ConfirmationStatus, DraftGuard, CONFIRMATION_LIFETIME};
use roomshare_dialogue::record::flow::Entry;
use roomshare_dialogue::record::{Confirmation, Definition, Drafts, FormSession, Stage};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, IntervalMonths};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, MemberId};
use roomshare_presentation::discord::validation;
use roomshare_presentation::history::accounting_history;
use roomshare_presentation::{discord, record};
use serde_json::json;

fn member(n: u64, name: &str, active: bool) -> Member {
    Member::new(
        MemberId::parse(&format!("M-{n}")).unwrap(),
        roomshare_domain::member::DisplayName::parse(name).unwrap(),
        None,
        if active {
            roomshare_domain::member::Participation::Active
        } else {
            roomshare_domain::member::Participation::Inactive
        },
    )
}

fn input() -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        title: "牛乳".into(),
        amount: "1201".into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    })
}

fn adjustment() -> RecordForm {
    RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "1201".into(),
            reason: "端数調整".into(),
        },
        reference: None,
    })
}

fn session(input: RecordForm, members: Vec<Member>) -> FormSession {
    FormSession {
        id: SessionId::parse("abcdefghijklmnopqrstuA").unwrap(),
        guild: GuildId::parse("1").unwrap(),
        actor: DiscordUserId::parse("1").unwrap(),
        channel: ChannelId::parse("1").unwrap(),
        expires: Timestamp::from_unix_millis(600_000).unwrap(),
        definition: Definition::V2,
        guard: None,
        members,
        input,
        stage: Stage::Basic,
        allowed_splits: vec![
            SplitMethod::Share(ShareSplit::Equal),
            SplitMethod::Share(ShareSplit::Ratio),
            SplitMethod::Amounts,
        ],
        change: None,
    }
}

fn receipt(preview: Preview, delivery: Delivery) -> Receipt {
    Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse("record").unwrap(),
            no: Some(RecordNo::new(1).unwrap()),
        },
        confirmation: ConfirmationId::restore("confirmation").unwrap(),
        preview,
        at: Timestamp::from_unix_millis(1000).unwrap(),
        delivery,
    }
}

#[test]
fn フォームの人物は同名と参加状態に応じた接尾辞を支払と負担と調整の全候補で示す() {
    let members = vec![
        member(1, "なつ", true),
        member(2, "なつ", false),
        member(3, "たろう", true),
        member(4, "はなこ", false),
    ];
    let expected = json!([
        {"label":"なつ（M-1）","value":"M-1","default":false},
        {"label":"たろう","value":"M-3","default":false},
        {"label":"なつ（M-2・停止中）","value":"M-2","default":false},
        {"label":"はなこ（停止中）","value":"M-4","default":false}
    ]);
    for (input, fields) in [
        (
            RecordForm::Expense(ExpenseForm::default()),
            vec!["payer", "participants"],
        ),
        (
            RecordForm::Adjustment(AdjustmentDraft {
                form: AdjustmentForm::default(),
                reference: None,
            }),
            vec!["increase", "decrease"],
        ),
    ] {
        let modal = record::modal(&session(input, members.clone())).unwrap();
        for field in fields {
            let c = modal["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["component"]["custom_id"] == field)
                .unwrap();
            assert_eq!(c["component"]["options"], expected, "{field}");
        }
    }
}

#[test]
fn 数値フォームの長い名前はutf16上限まで縮め同名と停止中の接尾辞を残す() {
    let long = "😀".repeat(32);
    for (members, expected) in [
        (
            vec![member(1, &long, true)],
            format!("{}…", "😀".repeat(22)),
        ),
        (
            vec![member(1, &long, false)],
            format!("{}…（停止中）", "😀".repeat(19)),
        ),
        (
            vec![member(1, &long, true), member(2, &long, true)],
            format!("{}…（M-1）", "😀".repeat(19)),
        ),
        (
            vec![member(1, &long, false), member(2, &long, true)],
            format!("{}…（M-1・停止中）", "😀".repeat(17)),
        ),
    ] {
        let mut s = session(
            RecordForm::Expense(ExpenseForm {
                participants: vec!["M-1".into()],
                ..ExpenseForm::default()
            }),
            members,
        );
        s.stage = Stage::Amounts;
        let modal = record::modal(&s).unwrap();
        assert_eq!(modal["components"][0]["label"], expected);
        assert_eq!(validation::validate_modal(&modal), Ok(()));
    }
}

#[test]
fn 確認と公開投稿の名前は記録内で同名のときだけ固定idを添える() {
    for (members, payer, first, second) in [
        (
            vec![
                member(1, "なつ", true),
                member(2, "たろう", true),
                member(3, "なつ", true),
            ],
            "なつ",
            "なつ",
            "たろう",
        ),
        (
            vec![member(1, "なつ", true), member(2, "なつ", true)],
            "なつ（M-1）",
            "なつ（M-1）",
            "なつ（M-2）",
        ),
    ] {
        let preview = calculate(&input(), &members).unwrap();
        let people = format!(
            "> **{first}**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **{second}**　600¹⁄₂円（**−600**¹⁄₂円）"
        );
        assert_eq!(
            record::summary(&preview),
            Ok(format!("### 牛乳　1,201円\n支払：{payer}\n\n{people}"))
        );
        assert_eq!(
            record::public_post(&receipt(preview, Delivery::Sent), Actor::Recurring).unwrap(),
            discord::embed_message(
                "牛乳　1,201円",
                &format!("支払：{payer}\n\n{people}\n\n-# 自動登録 ・ 1970/01/01（木）"),
                discord::COLOR_SUCCESS,
                vec![vec![discord::button("詳細", "v1:e:detail:record")]]
            )
        );
    }
}

#[test]
fn 均等と個別金額は分け方を省き比率だけ各人の重みと対象外を添える() {
    let members = vec![member(1, "なつ", true), member(2, "たろう", true)];
    for (method, amounts, participants, suffix1, suffix2, share1, share2) in [
        (
            SplitMethod::Share(ShareSplit::Equal),
            vec![],
            vec!["M-1", "M-2"],
            "",
            "",
            "600円",
            "600円",
        ),
        (
            SplitMethod::Amounts,
            vec![("M-1", "400"), ("M-2", "800")],
            vec!["M-1", "M-2"],
            "",
            "",
            "400円",
            "800円",
        ),
        (
            SplitMethod::Share(ShareSplit::Ratio),
            vec![],
            vec!["M-2"],
            " ／ 対象外",
            " ／ 比率 1",
            "0円",
            "1,200円",
        ),
    ] {
        let input = RecordForm::Expense(ExpenseForm {
            title: "牛乳".into(),
            amount: "1200".into(),
            payer: "M-1".into(),
            participants: participants.into_iter().map(Into::into).collect(),
            split: Some(method),
            amounts: amounts
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            ratios: [("M-2".into(), "1".into())].into(),
            ..ExpenseForm::default()
        });
        let preview = calculate(&input, &members).unwrap();
        let expected = format!("### 牛乳　1,200円\n支払：なつ\n\n> **なつ**　{share1}（**＋{share2}**）{suffix1}\n> **たろう**　{share2}（**−{share2}**）{suffix2}");
        assert_eq!(record::summary(&preview), Ok(expected.clone()));
        let post =
            record::public_post(&receipt(preview, Delivery::Sent), Actor::Recurring).unwrap();
        assert_eq!(
            post["embeds"][0]["description"],
            format!(
                "{}\n\n-# 自動登録 ・ 1970/01/01（木）",
                expected.strip_prefix("### 牛乳　1,200円\n").unwrap()
            )
        );
    }
}

#[test]
fn 配送済みだけテキストで件名と金額を示し未配送の三状態は警告カードで再確認できる() {
    let members = vec![member(1, "なつ", true), member(2, "たろう", true)];
    for (input, target) in [
        (input(), "**牛乳**（1,201円）"),
        (adjustment(), "**残高調整**（1,201円）"),
    ] {
        let preview = calculate(&input, &members).unwrap();
        let detail = discord::button("詳細", "v1:e:detail:record");
        let home = discord::button("共通メニューに戻る", "v1:n:home");
        assert_eq!(
            record::result(&receipt(preview.clone(), Delivery::Sent)),
            discord::message_rows(
                &format!("✅ {target}を登録しました\n-# #会計に投稿しました。"),
                vec![vec![detail.clone(), home.clone()]]
            )
        );
        for (delivery, text) in [
            (Delivery::Pending, "#会計への投稿待ちです。"),
            (
                Delivery::Sending,
                "投稿できたか確認できません。記録から3日間は、時間を置いて自動で投稿し直します。",
            ),
            (
                Delivery::Failed,
                "投稿できませんでした。記録から3日間は、時間を置いて自動で投稿し直します。",
            ),
        ] {
            assert_eq!(
                record::result(&receipt(preview.clone(), delivery)),
                discord::embed_message(
                    "⚠️ 登録済み（#会計への投稿未完了）",
                    &format!("{target}の記録は保存済みです。\n{text}"),
                    discord::COLOR_CONFIRM,
                    vec![vec![
                        detail.clone(),
                        discord::primary_button("結果を再確認", "v1:u:confirm:confirmation"),
                        home.clone()
                    ]]
                )
            );
        }
    }
}

#[test]
fn 準備中はdbを読まず操作名を示し理由があるときだけ次行に添える() {
    let record = || RecordKey::parse("record").unwrap();
    let guard = DraftGuard::first(RequestKey::parse("draft").unwrap());
    for (entry, id, operation) in [
        (Entry::New, "new", "立替登録"),
        (Entry::Adjustment(None), "adjust", "残高調整"),
        (
            Entry::Adjustment(Some(record())),
            "adjust:record",
            "残高調整",
        ),
        (
            Entry::Change(record(), ChangeIntent::Correct),
            "change:record:correct",
            "訂正・取消",
        ),
        (
            Entry::Change(record(), ChangeIntent::Cancel),
            "change:record:cancel",
            "訂正・取消",
        ),
        (Entry::Resume, "resume", "下書きから再開"),
        (
            Entry::Known(guard, Stage::Ratio),
            "d:draft:1:ratio",
            "下書きから再開",
        ),
    ] {
        for reason in ["", "保存を確認できませんでした。"] {
            let screen = record::progress(&entry, reason);
            let mut expected = format!("⏳ 準備中...\n**{operation}**");
            if !reason.is_empty() {
                expected.push('\n');
                expected.push_str(reason);
            }
            let expected = if reason.is_empty() {
                discord::message_rows(
                    &expected,
                    vec![vec![
                        discord::button("再確認", &format!("v1:r:{id}")),
                        discord::button("準備をやめる", "v1:n:home"),
                    ]],
                )
            } else {
                discord::embed_message(
                    "⚠️ エラー",
                    &expected,
                    discord::COLOR_DANGER,
                    vec![vec![
                        discord::button("再確認", &format!("v1:r:{id}")),
                        discord::button("準備をやめる", "v1:n:home"),
                    ]],
                )
            };
            assert_eq!(screen, expected, "{id}");
            assert_eq!(
                screen["components"][0]["components"][0]["custom_id"],
                format!("v1:r:{id}")
            );
            assert_eq!(validation::validate_message(&screen), Ok(()));
        }
    }
}

#[test]
fn 残高調整の確認は調整用の凡例と確定修正破棄の三行を示す() {
    let members = vec![member(1, "なつ", true), member(2, "たろう", true)];
    let input = adjustment();
    let mut drafts = Drafts::default();
    let now = Timestamp::from_unix_millis(1).unwrap();
    let draft = drafts
        .save(
            &RequestKey::parse("draft").unwrap(),
            None,
            input.clone(),
            None,
            now,
        )
        .unwrap();
    let confirmation = drafts.prepare(draft.guard(), &members, now).unwrap();
    let screen = record::confirmation(&confirmation, &session(input, members), None).unwrap();
    assert_eq!(screen["embeds"][0]["title"], "残高調整の登録確認");
    let body = screen["embeds"][0]["description"].as_str().unwrap();
    assert!(body.ends_with("\n\n-# ＋受取／−支払"), "{body}");
    assert!(!body.contains("負担額"));
    assert!(body.contains("残高を増やす人（＋）：なつ"));
    assert!(body.contains("残高を減らす人（−）：たろう"));
    assert!(body.contains("金額：1,201円"));
    assert_eq!(screen["components"].as_array().unwrap().len(), 3);
    assert_eq!(
        screen["components"][0]["components"],
        json!([discord::success_button(
            "この内容で登録",
            &format!("v1:u:confirm:{}", confirmation.id().as_str())
        )])
    );
    assert_eq!(screen["components"][1]["components"][0]["style"], 2);
    assert_eq!(
        screen["components"][2]["components"][0]["label"],
        "下書きを破棄"
    );
    assert_eq!(screen["components"][2]["components"][0]["style"], 4);
}

#[test]
fn 準備完了は立替と調整の名前だけを示す() {
    for (input, expected) in [(input(), "**立替登録**"), (adjustment(), "**残高調整**")] {
        assert_eq!(
            record::ready(&session(input, vec![])),
            discord::message_rows(
                expected,
                vec![vec![
                    discord::primary_button("入力フォームを開く", "v1:o:abcdefghijklmnopqrstuA"),
                    discord::button("準備をやめる", "v1:n:home")
                ]]
            )
        );
    }
}

#[test]
fn 訂正と取消の本人向け結果も固定idを出さず件名と金額と配送状況を示す() {
    let members = vec![member(1, "なつ", true), member(2, "たろう", true)];
    for (intent, kind) in [
        (ChangeIntent::Correct, "訂正"),
        (ChangeIntent::Cancel, "取消"),
    ] {
        for (input, target) in [
            (input(), "**牛乳**（1,201円）"),
            (adjustment(), "**残高調整**（1,201円）"),
        ] {
            let preview = calculate(&input, &members).unwrap();
            let mut r = receipt(preview.clone(), Delivery::Sent);
            r.kind = ReceiptKind::Changed {
                delta: change_delta(&preview, &preview, intent),
                target: Box::new(Change {
                    recurring: None,
                    record: r.record().clone(),
                    no: RecordNo::new(1).unwrap(),
                    original: EventSeq::new(1).unwrap(),
                    previous: EventSeq::new(1).unwrap(),
                    before: preview,
                    settled: false,
                    intent,
                    reason: ReasonInput::default(),
                }),
            };
            assert_eq!(
                record::result(&r),
                discord::message_rows(
                    &format!("✅ {target}を{kind}しました\n-# #会計に投稿しました。"),
                    vec![vec![
                        discord::button("詳細", "v1:e:detail:record"),
                        discord::button("共通メニューに戻る", "v1:n:home")
                    ]]
                )
            );
            r.delivery = Delivery::Failed;
            assert_eq!(record::result(&r), discord::embed_message(
                &format!("⚠️ {kind}済み（#会計への投稿未完了）"),
                &format!("{target}の記録は保存済みです。\n投稿できませんでした。記録から3日間は、時間を置いて自動で投稿し直します。"),
                discord::COLOR_CONFIRM,
                vec![vec![discord::button("詳細", "v1:e:detail:record"), discord::primary_button("結果を再確認", "v1:u:confirm:confirmation"), discord::button("共通メニューに戻る", "v1:n:home")]]
            ));
        }
    }
}

#[test]
fn 定期請求の期間は確認の凡例より前と公開投稿の先頭に固定idなしで示す() {
    let members = vec![member(1, "なつ", true), member(2, "たろう", true)];
    for (month, interval, period) in [
        ("2026-11", 1, "2026年11月分"),
        ("2026-12", 2, "2026年12月〜2027年1月分"),
    ] {
        let occurrence = BillingOccurrence {
            rule: BillingRuleNo::new(1).unwrap(),
            month: BillingMonth::parse(month).unwrap(),
            interval: IntervalMonths::new(interval).unwrap(),
        };
        let form = ExpenseForm {
            title: "牛乳".into(),
            amount: "1201".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            description: "買い出し".into(),
            ..ExpenseForm::default()
        };
        let input = RecordForm::Recurring(occurrence, form);
        let mut drafts = Drafts::default();
        let now = Timestamp::from_unix_millis(1).unwrap();
        let draft = drafts
            .save(
                &RequestKey::parse("draft").unwrap(),
                None,
                input.clone(),
                None,
                now,
            )
            .unwrap();
        let confirmation = drafts.prepare(draft.guard(), &members, now).unwrap();
        let screen =
            record::confirmation(&confirmation, &session(input, members.clone()), None).unwrap();
        assert_eq!(
            screen["embeds"],
            json!([{
                "title":"立替の登録確認", "color":0xF59E0B,
                "description":format!("### 牛乳　1,201円\n支払：なつ\n\n> **なつ**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **たろう**　600¹⁄₂円（**−600**¹⁄₂円）\n\n**説明**：買い出し\n\n**対象**：{period}\n\n-# 負担額（残高の変化：＋受取／−支払）")
            }])
        );
        let mut r = receipt(confirmation.preview().clone(), Delivery::Sent);
        r.recurring = Some(occurrence);
        assert_eq!(
            record::public_post(&r, Actor::Recurring).unwrap()["embeds"],
            json!([{
                "title":"牛乳　1,201円", "color":0x22C55E,
                "description":format!("**対象**：{period}\n\n支払：なつ\n\n> **なつ**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **たろう**　600¹⁄₂円（**−600**¹⁄₂円）\n\n-# 自動登録 ・ 1970/01/01（木）")
            }])
        );
    }
}

#[test]
fn 準備中は操作名と理由を添え読み込み遅延では青の再試行を示す() {
    assert_eq!(
        record::progress(&Entry::Adjustment(None), "保存を確認できませんでした。"),
        json!({
            "content":"", "embeds":[{"title":"⚠️ エラー", "color":0xEF4444, "description":"⏳ 準備中...\n**残高調整**\n保存を確認できませんでした。"}],
            "components":[{"type":1,"components":[
                {"type":2,"style":2,"label":"再確認","custom_id":"v1:r:adjust"},
                {"type":2,"style":2,"label":"準備をやめる","custom_id":"v1:n:home"}
            ]}],"allowed_mentions":{"parse":[]}
        })
    );
    assert_eq!(
        record::open_retry(&SessionId::from_bytes([1; 16])),
        json!({
            "content":"⏳ 読み込みに時間がかかっています", "embeds":[],
            "components":[{"type":1,"components":[{"type":2,"style":1,"label":"もう一度開く","custom_id":format!("v1:o:{}", SessionId::from_bytes([1; 16]))}]}],
            "allowed_mentions":{"parse":[]}
        })
    );
}

#[test]
fn 下書き競合と追加配分は注意カードで主操作と破棄を別行にする() {
    use common::screens::{at, input, rows, session};
    use discord::{button, embed_message, problem, COLOR_CONFIRM, COLOR_DANGER};
    let mut drafts = Drafts::default();
    let d = drafts
        .save(
            &RequestKey::parse("draft").unwrap(),
            None,
            input("1201"),
            None,
            at(),
        )
        .unwrap();
    let v = record::draft_choice(&d);
    assert_eq!(v["embeds"][0]["color"], COLOR_CONFIRM);
    assert_eq!(
        rows(&v),
        json!([[["下書きを再開", 1]], [["破棄して新しく始める", 4]]])
    );
    let s = session(input("1201"));
    let mut n = s.clone();
    n.stage = Stage::Ratio;
    n.id = SessionId::from_bytes([3; 16]);
    let v = record::input_summary(&d, "比率が未入力です。", &s, Some(&n)).unwrap();
    assert_eq!(v["embeds"][0]["color"], COLOR_CONFIRM);
    assert_eq!(
        rows(&v),
        json!([
            [["比率を入力", 1]],
            [["戻って修正", 2]],
            [["下書きを破棄", 4]]
        ])
    );
    assert_eq!(
        problem("保存できませんでした。"),
        embed_message(
            "⚠️ エラー",
            "保存できませんでした。",
            COLOR_DANGER,
            vec![vec![button("共通メニューに戻る", "v1:n:home")]]
        )
    );
}

#[test]
fn 遅れた投稿の印は_文字数の上限を超えるなら添えない() {
    use roomshare_presentation::delivery::posted_late;
    let post = |content: &str| serde_json::json!({"content": content});
    assert_eq!(posted_late(post("本文"))["content"], "-# 遅れて投稿\n本文");
    let full = post(&"あ".repeat(2000));
    assert_eq!(posted_late(full.clone()), full);
}

fn dated(on: &str) -> RecordForm {
    let RecordForm::Expense(form) = input() else {
        panic!("立替の入力")
    };
    RecordForm::Expense(ExpenseForm {
        expense_date: on.into(),
        ..form
    })
}

fn pair() -> Vec<Member> {
    vec![member(1, "なつ", true), member(2, "たろう", true)]
}

fn occurrence() -> BillingOccurrence {
    BillingOccurrence {
        rule: BillingRuleNo::new(1).unwrap(),
        month: BillingMonth::parse("2026-12").unwrap(),
        interval: IntervalMonths::new(1).unwrap(),
    }
}

fn correction(recurring: Option<BillingOccurrence>) -> Change {
    Change {
        recurring,
        record: RecordKey::parse("record").unwrap(),
        no: RecordNo::new(1).unwrap(),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before: calculate(&dated("2026-12-28"), &pair()).unwrap(),
        settled: false,
        intent: ChangeIntent::Correct,
        reason: ReasonInput::default(),
    }
}

// 2026-12-31 14:30 JST
fn now() -> Timestamp {
    Timestamp::from_unix_millis(1_798_695_000_000).unwrap()
}

#[test]
fn 詳しく設定の立替日の欄は_ふつうの立替にだけ出し定期支払いには訂正でも出さない() {
    let RecordForm::Expense(form) = dated("2026-12-28") else {
        panic!("立替の入力")
    };
    let description = "説明（任意・1000文字以内）";
    let with_date = vec!["立替日", description];
    for (input, change, labels) in [
        (dated("2026-12-28"), None, with_date.clone()),
        (dated("2026-12-28"), Some(correction(None)), with_date),
        (
            RecordForm::Recurring(occurrence(), form),
            None,
            vec![description],
        ),
        (
            dated("2026-12-28"),
            Some(correction(Some(occurrence()))),
            vec![description],
        ),
    ] {
        let mut s = session(input, pair());
        s.stage = Stage::Details;
        s.change = change;
        let modal = record::modal(&s).unwrap();
        let fields = modal["components"].as_array().unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|c| c["label"].as_str().unwrap())
                .collect::<Vec<_>>(),
            labels
        );
        if labels.len() == 2 {
            assert_eq!(fields[0]["component"]["value"], "2026/12/28");
        }
        // 欄を出さない立替に立替日を送っても、受け取らない。
        let sent = json!({"components":[
            {"type":18,"component":{"type":4,"custom_id":"expense_date","value":"12/28"}},
            {"type":18,"component":{"type":4,"custom_id":"description","value":""}}
        ]});
        assert_eq!(record::parse(&s, &sent).is_ok(), labels.len() == 2);
    }
}

#[test]
fn 投稿と会計履歴の登録の行には_操作した時刻でなく立替日だけを出す() {
    for (on, long, short) in [
        ("", "2026/12/31（木）", "2026/12/31"),
        ("2026-12-28", "2026/12/28（月）", "2026/12/28"),
        ("2027-01-05", "2027/01/05（火）", "2027/01/05"),
    ] {
        let mut r = receipt(calculate(&dated(on), &pair()).unwrap(), Delivery::Sent);
        r.at = now();
        let post = record::public_post(&r, Actor::Recurring).unwrap();
        let text = post["embeds"][0]["description"].as_str().unwrap();
        assert!(
            text.ends_with(&format!("\n\n-# 自動登録 ・ {long}")),
            "{text}"
        );
        let event = LedgerEvent::of_record(EventSeq::new(1).unwrap(), Actor::Recurring, r).unwrap();
        let page = accounting_history(&HistoryPage::new(vec![event], vec![], 0)).unwrap();
        assert_eq!(
            page["embeds"][0]["description"],
            format!("登録 **牛乳**　1,201円 ・ {short}"),
        );
    }
}

#[test]
fn 登録確認は立替日を必ず示し_未来の日付には注意を添え_定期支払いには示さない() {
    let summary = record::summary(&calculate(&input(), &pair()).unwrap()).unwrap();
    for (on, recurring, line) in [
        ("", None, "\n\n**立替日**：2026/12/31（木）"),
        ("2026-12-28", None, "\n\n**立替日**：2026/12/28（月）"),
        (
            "2027-01-05",
            None,
            "\n\n**立替日**：2027/01/05（火） ※未来の日付です",
        ),
        ("", Some(occurrence()), "\n\n**対象**：2026年12月分"),
    ] {
        let c = Confirmation::restore(
            ConfirmationId::restore("confirmation").unwrap(),
            DraftGuard::first(RequestKey::parse("draft").unwrap()),
            None,
            calculate(&dated(on), &pair()).unwrap().into(),
            now().checked_add(CONFIRMATION_LIFETIME).unwrap(),
            ConfirmationStatus::Pending,
        )
        .with_recurring(recurring);
        let screen = record::confirmation(&c, &session(dated(on), pair()), None).unwrap();
        assert_eq!(
            screen["embeds"][0]["description"],
            format!("{summary}{line}\n\n-# 負担額（残高の変化：＋受取／−支払）"),
        );
    }
}

#[test]
fn 立替日の訂正は_投稿に変わり方と訂正した日時を示す() {
    let mut r = receipt(
        calculate(&dated("2026-12-30"), &pair()).unwrap(),
        Delivery::Sent,
    );
    r.kind = ReceiptKind::Changed {
        target: Box::new(correction(None)),
        delta: vec![],
    };
    assert_eq!(
        record::change_post(&r, Actor::Recurring).unwrap()["embeds"][0]["description"],
        "立替日：2026/12/28（月） → 2026/12/30（水）\n\n残高の変化はありません\n\n-# 自動登録 ・ <t:1:f>",
    );
}
