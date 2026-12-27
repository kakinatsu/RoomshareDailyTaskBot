#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
use roomshare_application::billing::BillingSkip;
use roomshare_application::draft::{ConfirmationId, RequestKey};
use roomshare_application::ids::{ChannelId, GuildId, SessionId};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::query::{BalanceRow, HistoryPage, RecordDetail};
use roomshare_application::record::*;
use roomshare_application::settlement::{flow::PostStatus, Plan, Settlement};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, IntervalMonths};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, BookId, ExactAmount, MemberId, SettlementId};
use roomshare_presentation::discord::validation;
use roomshare_presentation::{discord::*, error::Problem, history, record, settlement};
use serde_json::{json, Value};

fn members() -> Vec<Member> {
    [(1, "なつ"), (2, "たろう")]
        .into_iter()
        .map(|(n, name)| {
            Member::new(
                MemberId::parse(&format!("M-{n}")).unwrap(),
                roomshare_domain::member::DisplayName::parse(name).unwrap(),
                None,
                roomshare_domain::member::Participation::Active,
            )
        })
        .collect()
}
fn input(amount: &str) -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        title: "牛乳".into(),
        amount: amount.into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    })
}
fn at() -> Timestamp {
    Timestamp::from_unix_millis(1000).unwrap()
}
fn by() -> Actor {
    Actor::Member(DiscordUserId::parse("1").unwrap())
}
fn receipt(input: &RecordForm, n: u64) -> Receipt {
    Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse(&format!("record{n}")).unwrap(),
            no: Some(RecordNo::new(n).unwrap()),
        },
        confirmation: ConfirmationId::restore(&format!("confirmation{n}")).unwrap(),
        guard: None,
        preview: calculate(input, &members()).unwrap(),
        at: at(),
        delivery: Delivery::Sent,
    }
}
fn events(amount: &str, count: u64) -> Vec<LedgerEvent> {
    (1..=count)
        .map(|n| {
            LedgerEvent::of_record(EventSeq::new(n).unwrap(), by(), receipt(&input(amount), n))
                .unwrap()
        })
        .collect()
}
fn render_history(events: Vec<LedgerEvent>, page: usize) -> Result<Value, Problem> {
    history::accounting_history(&HistoryPage::new(events, vec![], page))
}
fn render_detail(events: &[LedgerEvent], record: &str, page: usize) -> Result<Value, Problem> {
    let key = RecordKey::parse(record).unwrap();
    history::expense_detail(&RecordDetail::find(events.to_vec(), Some(&key))?, page)
}
fn book() -> BookId {
    BookId::parse("book").unwrap()
}
fn plan(events: &[LedgerEvent]) -> Plan {
    Plan::new(&book(), &members(), events).unwrap()
}
fn settled(plan: Plan) -> Settlement {
    Settlement {
        id: SettlementId::parse("S-1").unwrap(),
        confirmation: SessionId::from_bytes([1; 16]),
        actor: DiscordUserId::parse("1").unwrap(),
        at: at(),
        seq: EventSeq::after(plan.through).unwrap(),
        plan,
    }
}
fn body(v: &Value) -> String {
    std::iter::once(v["content"].as_str().unwrap_or(""))
        .chain(
            v["embeds"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|e| e["description"].as_str()),
        )
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .into()
}
fn rows(v: &Value) -> Value {
    json!(v["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!([c["label"], c["style"]]))
            .collect::<Vec<_>>())
        .collect::<Vec<_>>())
}
fn changed(input: &RecordForm, intent: ChangeIntent) -> Receipt {
    let mut r = receipt(input, 1);
    let ch = Change {
        recurring: None,
        settled: false,
        record: r.record().clone(),
        no: r.no().unwrap(),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before: r.preview.clone(),
        intent,
        reason: ReasonInput {
            preset: (intent == ChangeIntent::Cancel).then_some(ReasonPreset::Mistake),
            text: "誤登録".into(),
        },
    };
    r.kind = ReceiptKind::Changed {
        delta: change_delta(&ch.before, &r.preview, intent),
        target: Box::new(ch),
    };
    r
}
fn plan_id() -> SessionId {
    SessionId::from_bytes([4; 16])
}
fn session(input: RecordForm) -> FormSession {
    FormSession {
        id: SessionId::from_bytes([2; 16]),
        guild: GuildId::parse("1").unwrap(),
        actor: DiscordUserId::parse("1").unwrap(),
        channel: ChannelId::parse("1").unwrap(),
        expires: at(),
        definition: Definition::V2,
        guard: None,
        members: members(),
        input,
        stage: Stage::Basic,
        allowed_splits: vec![SplitMethod::Share(ShareSplit::Equal)],
        change: None,
    }
}

#[test]
fn 半円と帯分数は確認と登録と残高だけ整数部を強調し精算と取消は細字にする() {
    for (amount, share, positive, negative, plain_positive, plain_negative) in [
        (
            "1",
            "¹⁄₂円",
            "**＋**¹⁄₂円",
            "**−**¹⁄₂円",
            "＋¹⁄₂円",
            "−¹⁄₂円",
        ),
        (
            "1201",
            "600¹⁄₂円",
            "**＋600**¹⁄₂円",
            "**−600**¹⁄₂円",
            "＋600¹⁄₂円",
            "−600¹⁄₂円",
        ),
    ] {
        let form = input(amount);
        let mut drafts = Drafts::default();
        let draft = drafts
            .save(
                &RequestKey::parse("draft").unwrap(),
                None,
                form.clone(),
                None,
                at(),
            )
            .unwrap();
        let confirmation = drafts.prepare(draft.guard(), &members(), at()).unwrap();
        let p02 = record::confirmation(&confirmation, &session(form.clone()), None).unwrap();
        let l01 = record::public_post(&receipt(&form, 1), by()).unwrap();
        let people =
            format!("> **なつ**　{share}（{positive}）\n> **たろう**　{share}（{negative}）");
        assert!(body(&p02).contains(&people));
        assert!(body(&l01).contains(&people));

        let p = plan(&events(amount, 1));
        let balances = members()
            .into_iter()
            .zip(p.before.iter().map(|(_, value)| value.clone()))
            .map(|(member, amount)| BalanceRow { member, amount })
            .collect::<Vec<_>>();
        let s00 = record::balances(&balances);
        assert_eq!(
            body(&s00),
            format!("> **なつ**　{positive}\n> **たろう**　{negative}\n\n-# ＋受取／−支払")
        );
        let s01 = settlement::preview(&p, &plan_id(), 0).unwrap();
        assert!(body(&s01).contains(&format!(
            "> **なつ**　{plain_positive}\n> **たろう**　{plain_negative}"
        )));
        if amount == "1201" {
            assert!(body(&s01).contains("> **たろう → なつ　600円**"));
        }
        let l03 = record::change_post(&changed(&form, ChangeIntent::Cancel), by()).unwrap();
        assert!(body(&l03).contains(&format!(
            "> なつ：{plain_negative}\n> たろう：{plain_positive}"
        )));
        for screen in [p02, l01, s00, s01, l03] {
            assert_eq!(validation::validate_message(&screen), Ok(()));
            assert!(!body(&screen).contains("****"));
        }
    }
}

#[test]
fn 残高は桁を区切った青カードで同名の人だけ固定idを添える() {
    let people = members()
        .into_iter()
        .zip([24691, -24691].map(|numer| ExactAmount::new(numer.into(), 2.into()).unwrap()))
        .map(|(member, amount)| BalanceRow { member, amount })
        .collect::<Vec<_>>();
    assert_eq!(
        record::balances(&people),
        embed_message(
            "現在の残高",
            "> **なつ**　**＋12,345**¹⁄₂円\n> **たろう**　**−12,345**¹⁄₂円\n\n-# ＋受取／−支払",
            COLOR_ACCOUNTING,
            vec![
                vec![primary_button("精算案を見る", "v1:s:new")],
                vec![button("会計メニューに戻る", "v1:n:account")]
            ]
        )
    );
    let mut duplicate = people;
    duplicate[1].member = Member::new(
        duplicate[1].member.id().clone(),
        roomshare_domain::member::DisplayName::parse("なつ").unwrap(),
        duplicate[1].member.discord(),
        duplicate[1].member.participation(),
    );
    assert_eq!(body(&record::balances(&duplicate)), "> **なつ（M-1）**　**＋12,345**¹⁄₂円\n> **なつ（M-2）**　**−12,345**¹⁄₂円\n\n-# ＋受取／−支払");
    assert_eq!(validation::validate_message(&record::balances(&[])), Ok(()));
}

#[test]
fn 精算案は送金と残高と補足の順に並べ三行で確定と破棄を離す() {
    let p = plan(&events("1201", 1));
    let v = settlement::preview(&p, &plan_id(), 0).unwrap();
    assert_eq!(
        v["embeds"],
        json!([{"title":"今回の精算案", "color":COLOR_CONFIRM, "description":"**送金案**\n> **たろう → なつ　600円**\n\n**差引残高**（＋受取／−支払）\n> **なつ**　＋600¹⁄₂円\n> **たろう**　−600¹⁄₂円\n\n-# 対象 1件 ・ 前回精算 なし（初回） ～ 最終立替 <t:1:f>"}])
    );
    assert_eq!(
        rows(&v),
        json!([
            [["この案で精算を確定", 3]],
            [["対象を確認", 2], ["再計算", 2]],
            [["案を破棄", 4]]
        ])
    );
    let mut changes_only = p;
    changes_only.latest_expense_at = None;
    changes_only.previous_at = Some(at());
    assert!(
        body(&settlement::preview(&changes_only, &plan_id(), 0).unwrap())
            .ends_with("前回精算 <t:1:f> ～ 最終立替 なし（訂正・取消・調整のみ）")
    );
    assert!(
        body(&settlement::preview(&plan(&events("1", 1)), &plan_id(), 0).unwrap())
            .starts_with("**送金案**\n送金はありません。")
    );
}

#[test]
fn 対象と結果と公開投稿の繰越は端数があるときだけ表示し内部seqを隠す() {
    for (amount, carry) in [
        ("1200", ""),
        (
            "1201",
            "\n\n**繰越**\n> **なつ**　＋¹⁄₂円\n> **たろう**　−¹⁄₂円",
        ),
    ] {
        let es = events(amount, 1);
        let p = plan(&es);
        let target = settlement::targets(&book(), &p, &es, &plan_id(), 0).unwrap();
        let expected = if amount == "1200" {
            "登録 **牛乳** ・ <t:1:f>\n> **なつ**　＋600円\n> **たろう**　−600円"
        } else {
            "登録 **牛乳** ・ <t:1:f>\n> **なつ**　＋600¹⁄₂円\n> **たろう**　−600¹⁄₂円"
        };
        assert_eq!(body(&target), format!("{expected}{carry}"));
        assert!(!body(&target).contains("／>"));
        let r = settled(p);
        let post = settlement::public_post(&r).unwrap();
        assert_eq!(post["embeds"][0]["title"], "✅ 精算確定");
        assert_eq!(
            body(&post),
            format!("> **たろう → なつ　600円**{carry}\n\n-# <@1> ・ <t:1:f>")
        );
        for (status, color, title) in [
            (PostStatus::Sent, COLOR_SUCCESS, "✅ 精算確定"),
            (
                PostStatus::Pending,
                COLOR_CONFIRM,
                "⚠️ 精算確定（#会計への投稿未完了）",
            ),
            (
                PostStatus::Sending,
                COLOR_CONFIRM,
                "⚠️ 精算確定（#会計への投稿未完了）",
            ),
            (
                PostStatus::Failed,
                COLOR_CONFIRM,
                "⚠️ 精算確定（#会計への投稿未完了）",
            ),
        ] {
            let v = settlement::result(&book(), &r, &es, status, 0).unwrap();
            assert!(body(&v).contains(expected));
            assert!(!body(&v).contains("／>"));
            assert_eq!(v["embeds"][0]["color"], color);
            assert_eq!(v["embeds"][0]["title"], title);
            assert!(body(&v).ends_with("-# ID: S-1 ・ <@1> ・ <t:1:f>"));
            assert!(!body(&v).contains("seq"));
            assert_eq!(
                body(&v).matches("**繰越**").count(),
                usize::from(!carry.is_empty())
            );
            assert_eq!(
                rows(&v),
                json!([
                    [["残高を調整する", 2], ["現在の残高を見る", 2]],
                    [["履歴", 2], ["会計メニューに戻る", 2]]
                ])
            );
        }
        let mut empty = r.plan;
        empty.targets.clear();
        let v = settlement::preview(&empty, &plan_id(), 0).unwrap();
        assert_eq!(
            body(&v),
            format!("新しい未精算イベントはありません。{carry}")
        );
        assert_eq!(
            rows(&v),
            json!([[["再計算", 1]], [["会計メニューに戻る", 2]]])
        );
    }
    let es = events("24690", 1);
    assert!(
        body(&settlement::targets(&book(), &plan(&es), &es, &plan_id(), 0).unwrap())
            .contains("＋12,345円")
    );
    assert_eq!(
        settlement::screen(
            &book(),
            &roomshare_application::settlement::flow::SettlementScreen::Discarded
        )
        .unwrap(),
        message(
            "精算案を破棄しました。",
            vec![button("会計メニューに戻る", "v1:n:account")]
        )
    );
}

#[test]
fn 会計履歴は0件と10件と11件でページ数と選択肢と戻り先を保つ() {
    for (count, page, title, options) in [
        (0, 0, "会計履歴", 0),
        (10, 0, "会計履歴（1/1ページ）", 10),
        (11, 0, "会計履歴（1/2ページ）", 10),
        (11, 1, "会計履歴（2/2ページ）", 1),
        (11, 99, "会計履歴（2/2ページ）", 1),
    ] {
        let v = render_history(events("1201", count), page).unwrap();
        assert_eq!(v["embeds"][0]["title"], title);
        assert_eq!(v["embeds"][0]["color"], COLOR_ACCOUNTING);
        let actual = v["components"][0]["components"][0]["options"]
            .as_array()
            .map_or(0, Vec::len);
        assert_eq!(actual, options);
        assert_eq!(
            v["components"].as_array().unwrap().last().unwrap()["components"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["custom_id"],
            "v1:n:account"
        );
        assert_eq!(validation::validate_message(&v), Ok(()));
    }
    let v = render_history(events("1201", 1), 0).unwrap();
    assert_eq!(body(&v), "登録 **牛乳**　1,201円 ・ <t:1:d>");
    assert_eq!(
        v["components"][0]["components"][0],
        select_menu(
            "v1:e:history:pick",
            "詳しく見る項目を選ぶ",
            vec![select_option(
                "牛乳　1,201円",
                "v1:e:detail:record1:1",
                "登録"
            )]
        )
    );
}

#[test]
fn 精算と請求なしの履歴は記録idと操作者を出さず選択値に遷移先を保持する() {
    let mut es = events("1200", 1);
    let r = settled(plan(&es));
    es.push(LedgerEvent::of_settlement(r.seq, r.clone()).unwrap());
    let skip = BillingSkip {
        after: Some(r.seq),
        order: 1,
        occurrence: BillingOccurrence {
            rule: BillingRuleNo::new(1).unwrap(),
            month: BillingMonth::parse("2026-11").unwrap(),
            interval: IntervalMonths::new(2).unwrap(),
        },
        title: "電気代".into(),
        actor: r.actor,
        at: at(),
    };
    let mut second_skip = skip.clone();
    second_skip.order = 2;
    let v = history::accounting_history(&HistoryPage::new(es, vec![skip, second_skip], 0)).unwrap();
    assert_eq!(body(&v),"請求なし **電気代**（2026年11〜12月分） ・ <t:1:d>\n請求なし **電気代**（2026年11〜12月分） ・ <t:1:d>\n✅ 精算確定 ・ <t:1:d>\n登録 **牛乳**　1,200円 ・ <t:1:d>");
    assert_eq!(
        v["components"][0]["components"][0]["options"][0]["value"],
        "v1:b:occurrence:1:2026-11:1"
    );
    assert_eq!(
        v["components"][0]["components"][0]["options"][1]["value"],
        "v1:b:occurrence:1:2026-11:2"
    );
    assert_eq!(validation::validate_message(&v), Ok(()));
    assert_eq!(
        v["components"][0]["components"][0]["options"][2]["description"],
        "たろう → なつ 600円"
    );
    assert_eq!(
        v["components"][0]["components"][0]["options"][2]["value"],
        format!("v1:s:result:{}:0", r.confirmation.as_str())
    );
}

#[test]
fn 立替詳細は支払から始まり登録確認だけに件名と総額の見出しを残す() {
    let es = events("1201", 1);
    let v = render_detail(&es, "record1", 0).unwrap();
    assert_eq!(v["embeds"][0]["title"], "牛乳　1,201円");
    assert_eq!(body(&v), "支払：なつ\n\n> **なつ**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **たろう**　600¹⁄₂円（**−600**¹⁄₂円）\n\n-# ID: E-1 ・ <@1> ・ <t:1:f>");
    assert!(record::summary(&es[0].receipt().unwrap().preview)
        .unwrap()
        .starts_with("### 牛乳　1,201円\n支払：なつ"));
}

#[test]
fn 精算履歴の補足は送金額か送金なしを示し長い名前でも100utf16以内に収まる() {
    for (amount, expected) in [("1200", "たろう → なつ 600円"), ("1", "送金なし")] {
        let r = settled(plan(&events(amount, 1)));
        let es = [LedgerEvent::of_settlement(r.seq, r).unwrap()];
        let v = render_history(es.to_vec(), 0).unwrap();
        let option = &v["components"][0]["components"][0]["options"][0];
        assert_eq!(option["label"], "精算確定");
        assert_eq!(option["description"], expected);
    }
    let mut p = plan(&events("1200", 1));
    p.members[0] = Member::new(
        p.members[0].id().clone(),
        roomshare_domain::member::DisplayName::parse(&"😀".repeat(32)).unwrap(),
        p.members[0].discord(),
        p.members[0].participation(),
    );
    p.members[1] = Member::new(
        p.members[1].id().clone(),
        roomshare_domain::member::DisplayName::parse(&"😁".repeat(32)).unwrap(),
        p.members[1].discord(),
        p.members[1].participation(),
    );
    let r = settled(p);
    let v = render_history(vec![LedgerEvent::of_settlement(r.seq, r).unwrap()], 0).unwrap();
    let description = v["components"][0]["components"][0]["options"][0]["description"]
        .as_str()
        .unwrap();
    assert_eq!(description.encode_utf16().count(), 100);
    assert!(description.ends_with('…'));
    assert_eq!(validation::validate_message(&v), Ok(()));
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
    for (input, title, id) in [
        (input("1201"), "牛乳　1,201円", "E-1"),
        (adjustment, "残高調整　1,201円", "A-1"),
    ] {
        let registered =
            LedgerEvent::of_record(EventSeq::new(1).unwrap(), by(), receipt(&input, 1)).unwrap();
        let active = render_detail(std::slice::from_ref(&registered), "record1", 0).unwrap();
        assert_eq!(active["embeds"][0]["title"], title);
        assert_eq!(active["embeds"][0]["color"], COLOR_ACCOUNTING);
        assert!(body(&active).ends_with(&format!("-# ID: {id} ・ <@1> ・ <t:1:f>")));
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
fn 下書き競合と追加配分は注意カードで主操作と破棄を別行にする() {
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
    assert!(descriptions.ends_with("-# ID: E-1 ・ <@1> ・ <t:1:f>"));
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

#[test]
fn 表示リソースの絵文字は4種類の状態だけに限定する() {
    let locale: std::collections::BTreeMap<String, String> =
        serde_json::from_str(include_str!("../locales/ja.json")).unwrap();
    for (key, value) in locale {
        let plain = value.replace(['✅', '❌', '⏳'], "").replace("⚠️", "");
        assert!(!plain.chars().any(|c| matches!(c,'\u{2300}'..='\u{23ff}'|'\u{2600}'..='\u{27ff}'|'\u{1f000}'..='\u{1faff}'|'↩'|'↪')),"{key}: {value}");
    }
}

#[test]
fn 同名でも精算の公開投稿と対象に出ない人は固定id判定に入れない() {
    let es = events("1200", 1);
    let mut p = plan(&es);
    p.members.push(Member::new(
        MemberId::parse("M-3").unwrap(),
        roomshare_domain::member::DisplayName::parse("なつ").unwrap(),
        None,
        roomshare_domain::member::Participation::Active,
    ));
    assert!(body(&settlement::preview(&p, &plan_id(), 0).unwrap()).contains("なつ（M-1）"));
    assert!(!body(&settlement::targets(&book(), &p, &es, &plan_id(), 0).unwrap()).contains("M-1"));
    assert_eq!(
        body(&settlement::public_post(&settled(p.clone())).unwrap()),
        "> **たろう → なつ　600円**\n\n-# <@1> ・ <t:1:f>"
    );
    p.members[1] = Member::new(
        p.members[1].id().clone(),
        roomshare_domain::member::DisplayName::parse("なつ").unwrap(),
        p.members[1].discord(),
        p.members[1].participation(),
    );
    assert_eq!(
        body(&settlement::public_post(&settled(p)).unwrap()),
        "> **なつ（M-2） → なつ（M-1）　600円**\n\n-# <@1> ・ <t:1:f>"
    );
}

#[test]
fn 長い履歴の選択肢にも件名と金額を残し同じ記録のイベント値は重ねない() {
    let mut form = input("1201");
    let RecordForm::Expense(f) = &mut form else {
        panic!("立替が必要です")
    };
    f.title = "😀".repeat(100);
    let first = LedgerEvent::of_record(EventSeq::new(1).unwrap(), by(), receipt(&form, 1)).unwrap();
    let cancel = LedgerEvent::of_record(
        EventSeq::new(2).unwrap(),
        by(),
        changed(&form, ChangeIntent::Cancel),
    )
    .unwrap();
    let v = render_history(vec![first, cancel], 0).unwrap();
    let options = v["components"][0]["components"][0]["options"]
        .as_array()
        .unwrap();
    assert_eq!(options[0]["value"], "v1:e:detail:record1:2");
    assert_eq!(options[1]["value"], "v1:e:detail:record1:1");
    assert_eq!(
        options[0]["label"],
        format!("{}…　1,201円", "😀".repeat(46))
    );
    assert_eq!(validation::validate_message(&v), Ok(()));
}
