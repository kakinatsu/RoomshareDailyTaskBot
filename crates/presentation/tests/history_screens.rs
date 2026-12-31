#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
mod common;
use common::screens::*;
use roomshare_application::billing::BillingSkip;
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::query::HistoryPage;
use roomshare_application::record::*;
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, IntervalMonths};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::revision::EventSeq;
use roomshare_presentation::discord::validation;
use roomshare_presentation::{discord::*, history};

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
    assert_eq!(body(&v), "登録 **牛乳**　1,201円 ・ 1970/01/01");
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
    assert_eq!(body(&v),"請求なし **電気代**（2026年11〜12月分） ・ <t:1:d>\n請求なし **電気代**（2026年11〜12月分） ・ <t:1:d>\n✅ 精算確定 ・ <t:1:d>\n登録 **牛乳**　1,200円 ・ 1970/01/01");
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
