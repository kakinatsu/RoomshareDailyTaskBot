#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
mod common;
use common::screens::*;
use roomshare_application::ids::RequestKey;
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::Delivery;
use roomshare_application::record::*;
use roomshare_dialogue::record::Drafts;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::{ExactAmount, MemberId};
use roomshare_presentation::discord::validation;
use roomshare_presentation::{discord::*, record, settlement};
use serde_json::json;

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
            "登録 **牛乳** ・ 1970/01/01\n> **なつ**　＋600円\n> **たろう**　−600円"
        } else {
            "登録 **牛乳** ・ 1970/01/01\n> **なつ**　＋600¹⁄₂円\n> **たろう**　−600¹⁄₂円"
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
            (Delivery::Sent, COLOR_SUCCESS, "✅ 精算確定"),
            (
                Delivery::Pending,
                COLOR_CONFIRM,
                "⚠️ 精算確定（#会計への投稿未完了）",
            ),
            (
                Delivery::Sending,
                COLOR_CONFIRM,
                "⚠️ 精算確定（#会計への投稿未完了）",
            ),
            (
                Delivery::Failed,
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
