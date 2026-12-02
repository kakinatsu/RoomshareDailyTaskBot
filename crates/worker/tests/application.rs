#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
mod common;
use common::*;
use roomshare_application::draft::ConfirmationStatus;
use roomshare_application::ids::{ChannelId, GuildId, SessionId};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::SplitMethod;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_persistence::record::fixtures::ReceiptBody;
use roomshare_presentation::discord::{embed_message, COLOR_SUCCESS};
use roomshare_worker::error_text::Text;
use roomshare_worker::{application::*, presentation as ui};
use serde_json::json;

fn members() -> Vec<Member> {
    (1..=3).map(|i| member(i, &format!("利用者{i}"))).collect()
}
fn input() -> RecordForm {
    expense(|_| {})
}
fn lines(p: &Preview) -> Vec<Share> {
    p.expense_lines().unwrap()
}

fn share(p: &Preview, i: usize) -> String {
    mixed(lines(p)[i].share.as_rational(), false)
}
fn delta(p: &Preview, i: usize) -> String {
    mixed(lines(p)[i].delta.as_rational(), true)
}
fn session(members: Vec<Member>, input: RecordForm, stage: Stage) -> FormSession {
    FormSession {
        id: SessionId::parse("abcdefghijklmnopqrstuA").unwrap(),
        guild: GuildId::parse("1").unwrap(),
        actor: DiscordUserId::parse("1").unwrap(),
        channel: ChannelId::parse("1").unwrap(),
        expires: at(600_000),
        definition: Definition::V2,
        guard: None,
        members,
        input,
        stage,
        allowed_splits: vec![SplitMethod::Equal, SplitMethod::Ratio, SplitMethod::Amounts],
        change: None,
    }
}
fn ok(_: &Receipt) -> AppResult<()> {
    Ok(())
}
fn confirm(s: &mut Drafts, c: &Confirmation, g: &DraftGuard, now: u64) -> AppResult<Receipt> {
    s.confirm(
        c.id().as_str(),
        g,
        at(now),
        record(&format!("fake-{}", c.id().as_str())),
        ok,
    )
}
fn receipt(preview: Preview, at_ms: u64, delivery: Delivery) -> Receipt {
    Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: record("expense-internal"),
            no: Some(no(1)),
        },
        confirmation: cid("c"),
        guard: Some(guard("d", 1)),
        preview,
        at: at(at_ms),
        delivery,
    }
}

#[test]
fn 説明付きの立替は公開投稿に説明を出さず登録確認に残す() {
    let input = expense(|f| f.description = "週末の買い出し".into());
    let preview = calculate(&input, &members()).unwrap();
    let r = receipt(preview.clone(), 1795161600123, Delivery::Sent);
    let plain = receipt(
        calculate(&self::input(), &members()).unwrap(),
        1795161600123,
        Delivery::Sent,
    );
    assert_eq!(
        ui::public_post(&r, actor("1")),
        ui::public_post(&plain, actor("1"))
    );
    assert_eq!(
        ui::summary(&preview),
        Ok(format!(
            "{}\n\n**説明**：週末の買い出し",
            ui::summary(&plain.preview).unwrap()
        ))
    );
}

#[test]
fn 訂正確認は見出しをタイトルだけに示し理由と精算済みの注意を残す() {
    for (reason, settled, prefix) in [
        ("", false, ""),
        ("入力ミス", false, "**理由**：入力ミス\n\n"),
        (
            "入力ミス",
            true,
            "精算済みの明細です。差額は次回の精算に入ります。\n**理由**：入力ミス\n\n",
        ),
    ] {
        let mut target = change(false);
        target.reason.text = reason.into();
        target.settled = settled;
        let after = expense(|f| f.amount = "1200".into());
        let mut state = Drafts::default();
        let draft = state
            .save(&key("s"), None, after.clone(), Some(target), at(1))
            .unwrap();
        let c = state.prepare(draft.guard(), &members(), at(2)).unwrap();
        let s = session(members(), after, Stage::Basic);
        let screen = ui::confirmation(&c, "c", &s, None).unwrap();
        assert_eq!(
            screen["embeds"],
            json!([{
                "title":"訂正確認",
                "description":format!("{prefix}変更前\n牛乳 1,000円\n支払：利用者1\n\n各人の負担\n> 利用者1：333¹⁄₃円\n> 利用者2：333¹⁄₃円\n> 利用者3：333¹⁄₃円\n\n変更後\n牛乳 1,200円\n支払：利用者1\n\n各人の負担\n> 利用者1：400円\n> 利用者2：400円\n> 利用者3：400円\n\n残高の変化\n> 利用者1：＋133¹⁄₃円\n> 利用者2：−66²⁄₃円\n> 利用者3：−66²⁄₃円\n\n-# 負担額（残高の変化：＋受取／−支払）"),
                "color":0xF59E0B
            }]),
            "reason={reason}, settled={settled}"
        );
    }
}

#[test]
fn 取消確認と変更履歴はカードの見出しと理由と正確な変化を保持する() {
    let c = cancellation(&key("req"), change(true), at(7)).unwrap();
    let mut workspace = Drafts::default().workspace().clone();
    workspace.restore_confirmation(c.clone());
    let mut state = Drafts::from(workspace);
    let r = state
        .confirm(c.id().as_str(), c.guard(), at(8), record("unused"), ok)
        .unwrap();
    let expected = "**理由**：誤り\n\n変更前\n牛乳 1,000円\n支払：利用者1\n\n各人の負担\n> 利用者1：333¹⁄₃円\n> 利用者2：333¹⁄₃円\n> 利用者3：333¹⁄₃円\n\n変更後\n取消済み（有効な立替なし）\n\n残高の変化\n> 利用者1：−666²⁄₃円\n> 利用者2：＋333¹⁄₃円\n> 利用者3：＋333¹⁄₃円";
    assert_eq!(
        ui::cancel_confirmation_page(&c, 0).unwrap()["embeds"],
        json!([{"title":"⚠️ 取消確認","description":format!("{expected}\n\n-# ＋受取／−支払"),"color":0xEF4444}])
    );
    assert_eq!(
        ui::change_event_detail(&r, 0).unwrap()["embeds"],
        json!([{"title":"変更の詳細","description":format!("取消\n\n{expected}"),"color":0x3B82F6}])
    );
}

#[test]
fn 定期の回に紐づく立替でも_手動登録の公開投稿は本人を操作者として示す() {
    use roomshare_domain::billing::{
        BillingMonth, BillingOccurrence, BillingRuleNo, IntervalMonths,
    };
    let mut r = receipt(
        calculate(&input(), &members()).unwrap(),
        1795161600123,
        Delivery::Pending,
    );
    r.recurring = Some(BillingOccurrence {
        rule: BillingRuleNo::new(1).unwrap(),
        month: BillingMonth::parse("2026-11").unwrap(),
        interval: IntervalMonths::new(1).unwrap(),
    });
    let post = ui::public_post(&r, actor("1")).unwrap();
    assert!(post["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .starts_with("**対象**：2026年11月分\n\n"));
    assert!(post["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains("-# <@1>"));
    assert!(post["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains("2026年11月分"));
}

#[test]
fn exact_shares_and_signed_deltas_include_a_payer_outside_participants() {
    let p = calculate(&input(), &members()).unwrap();
    assert_eq!(share(&p, 0), "333¹⁄₃円");
    assert_eq!(delta(&p, 0), "＋666²⁄₃円");
    assert_eq!(delta(&p, 1), "−333¹⁄₃円");
    let mut i = input();
    form_of(&mut i).participants = vec!["M-2".into()];
    let p = calculate(&i, &members()).unwrap();
    assert_eq!(delta(&p, 0), "＋1000円");
    assert_eq!(delta(&p, 1), "−1000円");
}

#[test]
fn 比率の末尾の0は確認と公開投稿で省き_負担額と増減は丸めない() {
    let input = expense(|f| {
        f.amount = "1".into();
        f.participants = vec!["M-1".into(), "M-2".into()];
        f.split = Some(SplitMethod::Ratio);
        f.ratios = [("M-1".into(), "0.50".into()), ("M-2".into(), "1.00".into())].into();
    });
    let preview = calculate(&input, &members()).unwrap();
    let preview = roomshare_persistence::record::PreviewBody::try_from(&preview)
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!(
        ui::summary(&preview),
        Ok("### 牛乳　1円\n支払：利用者1\n\n> **利用者1**　¹⁄₃円（**＋**²⁄₃円） ／ 比率 0.5\n> **利用者2**　²⁄₃円（**−**²⁄₃円） ／ 比率 1".into())
    );
    let r = receipt(preview, 1795161600123, Delivery::Sent);
    assert_eq!(
        ui::public_post(&r, actor("1")).unwrap(),
        embed_message("牛乳　1円",
            "支払：利用者1\n\n> **利用者1**　¹⁄₃円（**＋**²⁄₃円） ／ 比率 0.5\n> **利用者2**　²⁄₃円（**−**²⁄₃円） ／ 比率 1\n\n-# <@1> ・ <t:1795161600:f>",
            COLOR_SUCCESS, vec![vec![ui::button("詳細", "v1:e:detail:expense-internal")]]
        )
    );
}

#[test]
fn 訂正フォームの準備を保存しても_入力画面と訂正内容の文言は変わらない() {
    let adjustment = |amount: &str| {
        RecordForm::Adjustment(AdjustmentDraft {
            form: roomshare_domain::adjustment::AdjustmentForm {
                increase: "M-1".into(),
                decrease: "M-2".into(),
                amount: amount.into(),
                reason: "精算の補正".into(),
            },
            reference: None,
        })
    };
    let forms = [
        (input(), Stage::Basic),
        (
            expense(|f| {
                f.amount = "1201".into();
                f.split = Some(SplitMethod::Ratio);
                f.ratios = [
                    ("M-1".into(), "0.5".into()),
                    ("M-2".into(), "1".into()),
                    ("M-3".into(), "1.5".into()),
                ]
                .into();
            }),
            Stage::Ratio,
        ),
        (
            expense(|f| {
                f.amount = "1200".into();
                f.split = Some(SplitMethod::Amounts);
                f.amounts = [
                    ("M-1".into(), "0".into()),
                    ("M-2".into(), "800".into()),
                    ("M-3".into(), "400".into()),
                ]
                .into();
            }),
            Stage::Amounts,
        ),
    ];
    let expense_changes = forms.map(|(form, stage)| {
        let mut after = form.clone();
        form_of(&mut after).title = "訂正後の件名".into();
        (form, after, stage)
    });
    let changes =
        expense_changes
            .into_iter()
            .chain([(adjustment("1200"), adjustment("1300"), Stage::Basic)]);
    for (form, after, stage) in changes {
        let before = calculate(&form, &members()).unwrap();
        let after_preview = calculate(&after, &members()).unwrap();
        let mut original = session(members(), after, stage);
        original.change = Some(Change {
            recurring: None,
            record: record("stored-target"),
            no: no(1),
            original: EventSeq::new(1).unwrap(),
            previous: EventSeq::new(1).unwrap(),
            before,
            settled: false,
            intent: ChangeIntent::Correct,
            reason: ReasonInput {
                preset: None,
                text: "確認して訂正".into(),
            },
        });
        let json = roomshare_persistence::record::session_json(&original).unwrap();
        let restored =
            roomshare_persistence::record::session_from_json(&json, original.guild, original.actor)
                .unwrap();
        assert_eq!(ui::modal(&restored).unwrap(), ui::modal(&original).unwrap());
        assert_eq!(
            ui::change_summary(restored.change.as_ref().unwrap(), &after_preview).unwrap(),
            ui::change_summary(original.change.as_ref().unwrap(), &after_preview).unwrap()
        );
        assert_eq!(restored, original);
    }
}
#[test]
fn existing_exact_calculator_handles_ratios_zero_and_amount_mismatch() {
    let mut i = input();
    let f = form_of(&mut i);
    f.split = Some(SplitMethod::Ratio);
    f.ratios = [
        ("M-1".into(), "0.5".into()),
        ("M-2".into(), "1".into()),
        ("M-3".into(), "1.5".into()),
    ]
    .into();
    assert_eq!(share(&calculate(&i, &members()).unwrap(), 0), "166²⁄₃円");
    form_of(&mut i).ratios.insert("M-1".into(), "0".into());
    assert!(calculate(&i, &members()).is_err());
    let f = form_of(&mut i);
    f.split = Some(SplitMethod::Amounts);
    f.amounts = [
        ("M-1".into(), "0".into()),
        ("M-2".into(), "200".into()),
        ("M-3".into(), "800".into()),
    ]
    .into();
    assert_eq!(share(&calculate(&i, &members()).unwrap(), 0), "0円");
    form_of(&mut i).amounts.insert("M-3".into(), "799".into());
    assert!(calculate(&i, &members()).is_err());
    i = input();
    form_of(&mut i).participants.clear();
    assert!(calculate(&i, &members()).is_err());
    i = input();
    form_of(&mut i).amount = "9".repeat(100);
    assert!(calculate(&i, &members()).is_ok());
    form_of(&mut i).amount.push('9');
    assert!(calculate(&i, &members()).is_err());
}
#[test]
fn replay_preserves_receipt_after_draft_expiry_and_never_readopts_used_session() {
    let mut s = Drafts::default();
    let d = s.save(&key("session"), None, input(), None, at(0)).unwrap();
    let c = s.prepare(d.guard(), &members(), at(1)).unwrap();
    let r = confirm(&mut s, &c, d.guard(), 2).unwrap();
    assert_eq!(confirm(&mut s, &c, d.guard(), 100_000_000).unwrap(), r);
    assert_eq!(s.workspace().receipts().count(), 1);
    assert_eq!(
        s.save(&key("session"), None, input(), None, at(100_000_000))
            .unwrap()
            .guard(),
        d.guard()
    );
    assert!(s.workspace().draft().is_none());
    let mut changed = input();
    form_of(&mut changed).title = "別の入力".into();
    assert!(s.save(&key("session"), None, changed, None, at(4)).is_err());
    assert!(s
        .save(&key("different-session"), None, input(), None, at(4))
        .is_ok());
}
#[test]
fn stale_revision_and_expired_confirmation_cannot_commit() {
    let mut s = Drafts::default();
    let d = s.save(&key("a"), None, input(), None, at(0)).unwrap();
    let c = s.prepare(d.guard(), &members(), at(1)).unwrap();
    let newer = s
        .save(&key("b"), Some(d.guard()), input(), None, at(2))
        .unwrap();
    assert!(confirm(&mut s, &c, d.guard(), 3).is_err());
    assert!(s
        .save(&key("c"), Some(d.guard()), input(), None, at(3))
        .is_err());
    let c = s.prepare(newer.guard(), &members(), at(3)).unwrap();
    assert!(confirm(&mut s, &c, newer.guard(), 600_003).is_err());
    assert_eq!(s.workspace().receipts().count(), 0);
}
#[test]
fn a_rejected_commit_changes_nothing_and_the_same_confirmation_can_still_commit() {
    let mut s = Drafts::default();
    let d = s.save(&key("a"), None, input(), None, at(0)).unwrap();
    let c = s.prepare(d.guard(), &members(), at(1)).unwrap();
    let before = s.clone();
    let refused = s.confirm(c.id().as_str(), d.guard(), at(2), record("r"), |_| {
        Err(AppError::Confirmation(ConfirmationError::CannotCommit))
    });
    assert!(refused.is_err());
    assert_eq!(s, before);
    assert!(confirm(&mut s, &c, d.guard(), 3).is_ok());
}
#[test]
fn a_new_record_gets_the_fresh_key_and_a_placeholder_number_until_the_store_numbers_it() {
    let mut s = Drafts::default();
    let d = s.save(&key("a"), None, input(), None, at(0)).unwrap();
    let c = s.prepare(d.guard(), &members(), at(1)).unwrap();
    let r = s
        .confirm(c.id().as_str(), d.guard(), at(2), record("expense-9"), ok)
        .unwrap();
    assert_eq!(r.record().as_str(), "expense-9");
    assert_eq!(r.no(), None);
    assert_eq!(ui::receipt_label(&r), format!("E-{}", c.id().as_str()));
    assert_eq!(r.delivery, Delivery::Pending);
    assert_eq!(r.at, at(2));
}
#[test]
fn render_and_parse_five_labels_distinguishes_empty_and_missing_and_rejects_wrong_shapes() {
    let mut s = session(members(), input(), Stage::Basic);
    s.definition = Definition::V1;
    for v in [
        ui::menu(),
        ui::account(),
        ui::temporary(),
        ui::progress("new", "準備中"),
        ui::ready(&s),
    ] {
        ui::validate_message(&v).unwrap();
    }
    let modal = ui::modal(&s).unwrap();
    assert_eq!(modal["components"].as_array().unwrap().len(), 5);
    let mut submission = modal.clone();
    for label in submission["components"].as_array_mut().unwrap() {
        let c = &mut label["component"];
        if c["type"] != 4 {
            let selected: Vec<_> = c["options"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["default"] == true)
                .map(|o| o["value"].clone())
                .collect();
            c["values"] = json!(selected);
        }
    }
    assert_eq!(ui::parse(&s, &submission).unwrap(), input());
    submission["components"][3]["component"]["values"] = json!([]);
    let mut empty = ui::parse(&s, &submission).unwrap();
    assert!(form_of(&mut empty).participants.is_empty());
    submission["components"][3]["component"]
        .as_object_mut()
        .unwrap()
        .remove("values");
    assert!(ui::parse(&s, &submission).is_err());
    let mut wrong = modal.clone();
    wrong["components"][0]["type"] = json!(1);
    assert!(ui::parse(&s, &wrong).is_err());
    let mut long = modal;
    long["components"][0]["label"] = json!("あ".repeat(46));
    assert!(ui::validate_modal(&long).is_err());
}

#[test]
fn discard_replace_and_confirm_have_one_winner_in_each_order() {
    for first in ["discard", "replace", "confirm"] {
        let mut state = Drafts::default();
        let draft = state.save(&key("a"), None, input(), None, at(0)).unwrap();
        let g = draft.guard();
        let c = state.prepare(g, &members(), at(1)).unwrap();
        let request = key("request");
        match first {
            "discard" => {
                state.discard(g, &request, at(2)).unwrap();
                assert!(confirm(&mut state, &c, g, 3).is_err());
                assert!(state.discard(g, &request, at(4)).is_ok());
            }
            "replace" => {
                let newer = state
                    .replace(g, &request, &key("b"), input(), None, at(2))
                    .unwrap();
                assert!(confirm(&mut state, &c, g, 3).is_err());
                assert_eq!(
                    state
                        .replace(g, &request, &key("c"), input(), None, at(4))
                        .unwrap()
                        .guard(),
                    newer.guard()
                );
                assert_eq!(state.workspace().draft().unwrap().guard(), newer.guard());
            }
            _ => {
                let receipt = confirm(&mut state, &c, g, 2).unwrap();
                assert!(state.discard(g, &request, at(3)).is_err());
                assert!(state
                    .replace(g, &key("replace"), &key("b"), input(), None, at(3))
                    .is_err());
                assert_eq!(confirm(&mut state, &c, g, 100_000_000).unwrap(), receipt);
            }
        }
    }
}

#[test]
fn five_numeric_labels_fit_and_m1_session_keeps_its_original_split_candidates() {
    let mut m = members();
    m.extend((4..=5).map(|i| member(i, &"😀".repeat(32))));
    let mut i = input();
    let f = form_of(&mut i);
    f.participants = m.iter().map(|m| m.id().as_str().into()).collect();
    f.split = Some(SplitMethod::Ratio);
    let mut s = session(m, i, Stage::Ratio);
    s.guard = Some(guard("draft", 1));
    let form = ui::modal(&s).unwrap();
    assert_eq!(form["components"].as_array().unwrap().len(), 5);
    assert!(form["components"][4]["label"]
        .as_str()
        .unwrap()
        .ends_with("（M-5）"));
    // M1 の準備（分け方の候補を持たない形）を保存層から読むと、候補は均等だけ。
    let mut old: serde_json::Value =
        serde_json::from_str(&roomshare_persistence::record::session_json(&s).unwrap()).unwrap();
    old["definition"] = json!(1);
    old["stage"] = json!("basic");
    old["input"]["split"] = json!("equal");
    old.as_object_mut().unwrap().remove("allowed_splits");
    let old = roomshare_persistence::record::session_from_json(&old.to_string(), s.guild, s.actor)
        .unwrap();
    assert_eq!(old.allowed_splits, [SplitMethod::Equal]);
    let modal = ui::modal(&old).unwrap();
    assert_eq!(
        modal["components"][4]["component"]["options"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn bot_permission_overwrites_follow_everyone_roles_then_member_and_admin_bypass() {
    use roomshare_worker::permissions::can_post;
    let member = json!({"user":{"id":"bot"},"roles":["r"]});
    let mut channel = json!({"type":0,"guild_id":"guild","permission_overwrites":[]});
    let roles = json!([{"id":"guild","permissions":"68608"},{"id":"r","permissions":"0"}]);
    assert!(can_post("guild", "bot", &member, &roles, &channel));
    channel["permission_overwrites"] = json!([{"id":"guild","type":0,"deny":"2048","allow":"0"}]);
    assert!(!can_post("guild", "bot", &member, &roles, &channel));
    channel["permission_overwrites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"r","type":0,"deny":"0","allow":"2048"}));
    assert!(can_post("guild", "bot", &member, &roles, &channel));
    channel["permission_overwrites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"bot","type":1,"deny":"2048","allow":"0"}));
    assert!(!can_post("guild", "bot", &member, &roles, &channel));
    let admin = json!([{"id":"guild","permissions":"8"}]);
    assert!(can_post("guild", "bot", &member, &admin, &channel));
    channel["type"] = json!(11);
    assert!(!can_post("guild", "bot", &member, &admin, &channel));
}

#[test]
fn 履歴参照は送信権限を求めず_ロールと個人の上書きと管理者権限を反映する() {
    use roomshare_worker::permissions::can_read_history;
    let member = json!({"user":{"id":"bot"},"roles":["r"]});
    for (permissions, overwrites, expected) in [
        ("66560", json!([]), true),
        ("3072", json!([]), false),
        (
            "66560",
            json!([{"id":"guild","type":0,"deny":"65536","allow":"0"}]),
            false,
        ),
        (
            "1024",
            json!([{"id":"r","type":0,"deny":"0","allow":"65536"}]),
            true,
        ),
        (
            "66560",
            json!([{"id":"bot","type":1,"deny":"65536","allow":"0"}]),
            false,
        ),
        (
            "8",
            json!([{"id":"bot","type":1,"deny":"65536","allow":"0"}]),
            true,
        ),
    ] {
        let roles = json!([{"id":"guild","permissions":permissions},{"id":"r","permissions":"0"}]);
        let channel = json!({"type":0,"guild_id":"guild","permission_overwrites":overwrites});
        assert_eq!(
            can_read_history("guild", "bot", &member, &roles, &channel),
            expected,
            "permissions={permissions}, channel={channel}"
        );
    }
}

#[test]
fn long_exact_fractions_use_embeds_without_truncating_a_persons_amounts() {
    let mut people = members();
    people.extend((4..=5).map(|i| member(i, &format!("利用者{i}"))));
    let mut i = input();
    let f = form_of(&mut i);
    f.amount = "9".repeat(100);
    f.participants = people.iter().map(|m| m.id().as_str().into()).collect();
    f.split = Some(SplitMethod::Ratio);
    f.ratios = people
        .iter()
        .enumerate()
        .map(|(index, m)| {
            (
                m.id().as_str().into(),
                if index == 0 {
                    "9".repeat(100)
                } else {
                    format!("0.{}{}", "0".repeat(97), index)
                },
            )
        })
        .collect();
    let preview = calculate(&i, &people).unwrap();
    let summary = ui::summary(&preview).unwrap();
    assert!(summary.encode_utf16().count() > 2000);
    let message = ui::message(&summary, vec![]);
    ui::validate_message(&message).unwrap();
    let combined = message["embeds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["description"].as_str().unwrap())
        .collect::<Vec<_>>()
        .concat();
    assert_eq!(combined, summary);
    for l in lines(&preview) {
        assert!(combined.contains(&ui::grouped_number(&mixed(l.share.as_rational(), false))));
        assert!(
            combined.contains(&roomshare_presentation::amount::emphasized(
                &ui::grouped_number(&mixed(l.delta.as_rational(), true))
            ))
        );
    }
    ui::public_post(&receipt(preview, 1795161600123, Delivery::Sent), actor("1")).unwrap();
}

#[test]
fn メニューの戻るボタンは行き先を示し編集と区別する() {
    assert_eq!(
        ui::menu()["components"][0]["components"][1]["label"],
        "会計"
    );
    assert_eq!(ui::account()["content"], "### 会計メニュー");
    assert_eq!(
        ui::account()["components"][2]["components"][0]["label"],
        "共通メニューに戻る"
    );
    assert_eq!(
        ui::temporary()["components"][1]["components"][0]["label"],
        "会計メニューに戻る"
    );
    assert_eq!(
        ui::problem("error")["components"][0]["components"][0]["label"],
        "共通メニューに戻る"
    );
    assert_eq!(
        ui::progress("new", "pending")["components"][0]["components"][1]["label"],
        "準備をやめる"
    );
}

#[test]
fn 保存から復元した公開投稿は_見出しと引用行と桁区切りと人物名と日時を保つ() {
    let mut i = input();
    let f = form_of(&mut i);
    f.title = "ラーメン".into();
    f.amount = "2100".into();
    let r = receipt(
        calculate(&i, &members()).unwrap(),
        1795161600123,
        Delivery::Sent,
    );
    let r = ReceiptBody::encode(&r).unwrap().decode().unwrap();
    let post = ui::public_post(&r, actor("1")).unwrap();
    assert_eq!(post["embeds"][0]["description"], "支払：利用者1\n\n> **利用者1**　700円（**＋1,400円**）\n> **利用者2**　700円（**−700円**）\n> **利用者3**　700円（**−700円**）\n\n-# <@1> ・ <t:1795161600:f>");
    // 記録の番号は公開の投稿に出さない（詳細のボタンが内部の名前で記録を指す）。
    assert!(!post["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains("E-1"));
    assert_eq!(post["allowed_mentions"], json!({"parse":[]}));
    let other = ui::public_post(&r, actor("999")).unwrap();
    assert!(other["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains("-# <@999>"));
    assert_eq!(other["allowed_mentions"], json!({"parse":[]}));
}

#[test]
fn 公開投稿は整数部だけ桁区切りにし分子分母は区切らず比率は入力どおりに示す() {
    let mut i = input();
    let f = form_of(&mut i);
    f.amount = "1001".into();
    f.participants = vec!["M-1".into(), "M-2".into()];
    f.split = Some(SplitMethod::Ratio);
    f.ratios = [("M-1".into(), "1".into()), ("M-2".into(), "1002".into())].into();
    let r = receipt(calculate(&i, &members()).unwrap(), 1000, Delivery::Sent);
    let post = ui::public_post(&r, actor("1")).unwrap();
    assert!(post["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains("> **利用者1**　¹⁰⁰¹⁄₁₀₀₃円（**＋1,000**²⁄₁₀₀₃円） ／ 比率 1"));
    assert!(post["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains(" ／ 比率 1002"));
    assert_eq!(share(&r.preview, 0), "¹⁰⁰¹⁄₁₀₀₃円");
}

#[test]
fn 確認は桁区切りの負担額を示し修正と破棄を別行にする() {
    let mut state = Drafts::default();
    let draft = state.save(&key("s"), None, input(), None, at(1)).unwrap();
    let c = state.prepare(draft.guard(), &members(), at(2)).unwrap();
    let mut s = session(members(), input(), Stage::Basic);
    s.guard = Some(draft.guard().clone());
    s.allowed_splits = vec![SplitMethod::Equal];
    let form = ui::modal(&s).unwrap();
    assert_eq!(
        form["components"][2]["component"]["options"][0]["label"],
        "利用者1"
    );
    let confirmation = ui::confirmation(&c, "c", &s, None).unwrap();
    assert_eq!(confirmation["embeds"][0]["description"], "### 牛乳　1,000円\n支払：利用者1\n\n> **利用者1**　333¹⁄₃円（**＋666**²⁄₃円）\n> **利用者2**　333¹⁄₃円（**−333**¹⁄₃円）\n> **利用者3**　333¹⁄₃円（**−333**¹⁄₃円）\n\n-# 負担額（残高の変化：＋受取／−支払）");
    assert_eq!(
        confirmation["components"][1]["components"][0]["label"],
        "戻って修正"
    );
    let summary = ui::input_summary(&draft, "reason", &s, None).unwrap();
    assert_eq!(summary["embeds"][0]["description"], "入力を保存しました\n牛乳 1,000円\n分け方：均等\n負担する人：\n利用者1：未入力\n利用者2：未入力\n利用者3：未入力\nreason");
    let receipt = confirm(&mut state, &c, draft.guard(), 3).unwrap();
    assert_eq!(
        ui::result(&receipt)["embeds"][0]["description"],
        "**牛乳**（1,000円）の記録は保存済みです。\n投稿処理前です。"
    );
}

#[test]
fn 訂正確認の全ページは詳細と理由を修正行に保ち最終ページだけ確定できる() {
    let people: Vec<_> = (1..=5).map(|n| member(n, &"名".repeat(32))).collect();
    let mut old = input();
    let f = form_of(&mut old);
    f.title = "題".repeat(100);
    f.description = "説".repeat(1000);
    f.amount = "9".repeat(100);
    f.participants = people.iter().map(|m| m.id().as_str().into()).collect();
    f.split = Some(SplitMethod::Ratio);
    f.ratios = [
        ("M-1".into(), "9".repeat(100)),
        ("M-2".into(), format!("0.{}1", "0".repeat(98))),
        ("M-3".into(), "3".repeat(100)),
        ("M-4".into(), "7".repeat(100)),
        ("M-5".into(), "1".repeat(100)),
    ]
    .into();
    let before = calculate(&old, &people).unwrap();
    let mut new = old.clone();
    let f = form_of(&mut new);
    f.payer = "M-2".into();
    f.amount = "8".repeat(100);
    f.title = "変".repeat(100);
    f.description = "更".repeat(1000);
    f.ratios.insert("M-3".into(), "2".repeat(100));
    f.ratios.insert("M-4".into(), "4".repeat(100));
    f.ratios.insert("M-5".into(), "6".repeat(100));
    f.ratios.insert("M-1".into(), "5".repeat(100));
    f.ratios
        .insert("M-2".into(), format!("0.{}7", "0".repeat(98)));
    let after = calculate(&new, &people).unwrap();
    let change = Change {
        recurring: None,
        settled: false,
        record: record("expense"),
        no: no(1),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before,
        intent: ChangeIntent::Correct,
        reason: ReasonInput {
            preset: None,
            text: "理".repeat(200),
        },
    };
    let mut state = Drafts::default();
    let draft = state
        .save(
            &key("session"),
            None,
            new.clone(),
            Some(change.clone()),
            at(1),
        )
        .unwrap();
    let g = draft.guard().clone();
    let c = Confirmation::restore(
        cid("confirmation"),
        g.clone(),
        Some(change.clone()),
        after.clone().into(),
        at(100),
        ConfirmationStatus::Pending,
    );
    let mut s = session(people, new, Stage::Basic);
    s.change = Some(change.clone());
    s.guard = Some(g.clone());
    s.allowed_splits = vec![SplitMethod::Ratio];
    let mut all = String::new();
    let mut page = 0;
    loop {
        let mut numbers = s.clone();
        numbers.id = SessionId::from_bytes([2; 16]);
        numbers.stage = Stage::Ratio;
        let mut details = s.clone();
        details.id = SessionId::from_bytes([3; 16]);
        details.stage = Stage::Details;
        let mut reason = s.clone();
        reason.id = SessionId::from_bytes([4; 16]);
        reason.stage = Stage::Reason;
        let v = ui::draft_screen(&roomshare_application::record::flow::DraftScreen {
            draft: draft.clone(),
            confirmation: Ok(c.clone()),
            basic: s.clone(),
            numbers: Some(numbers),
            details: Some(details),
            reason: Some(reason),
            page,
            entry: roomshare_application::record::flow::Entry::Resume,
        });
        let edits = v["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| {
                row["components"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|b| b["label"] == "戻って修正")
            })
            .unwrap();
        assert_eq!(
            edits["components"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| (b["label"].clone(), b["style"].clone()))
                .collect::<Vec<_>>(),
            vec![
                (json!("戻って修正"), json!(2)),
                (json!("負担の数値を修正"), json!(2)),
                (json!("詳しく設定"), json!(2)),
                (json!("理由を入力・変更"), json!(2))
            ]
        );
        assert!(v["components"].as_array().unwrap().len() <= 4);
        ui::validate_message(&v).unwrap();
        all.push_str(v["content"].as_str().unwrap());
        if let Some(es) = v["embeds"].as_array() {
            for e in es {
                all.push_str(e["description"].as_str().unwrap());
            }
        }
        let buttons = v["components"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|r| r["components"].as_array().unwrap());
        let next = buttons.clone().any(|b| b["label"] == "次のページ");
        assert_eq!(
            buttons.clone().any(|b| b["label"] == "この内容で訂正"),
            !next
        );
        if !next {
            break;
        }
        page += 1;
        assert!(page < 20);
    }
    assert!(page > 0);
    let delta = change_delta(&change.before, &after, ChangeIntent::Correct);
    for (_, v) in delta.iter() {
        assert!(all.replace(',', "").contains(&mixed(v.as_rational(), true)));
    }
    let r = Receipt {
        recurring: None,
        kind: ReceiptKind::Changed {
            target: Box::new(change),
            delta: delta.clone(),
        },
        confirmation: cid("confirmation"),
        guard: Some(g),
        preview: after,
        at: at(1),
        delivery: Delivery::Pending,
    };
    let post = ui::change_post(&r, actor("1")).unwrap();
    ui::validate_message(&post).unwrap();
    let mut closed = r.clone();
    let ReceiptKind::Changed { target, .. } = &mut closed.kind else {
        unreachable!()
    };
    target.settled = true;
    ui::validate_message(&ui::change_post(&closed, actor("1")).unwrap()).unwrap();
    let public = post["content"].as_str().unwrap().to_string()
        + "\n"
        + &post
            .get("embeds")
            .and_then(serde_json::Value::as_array)
            .map(|es| {
                es.iter()
                    .map(|e| e["description"].as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_else(|| post["content"].as_str().unwrap().into());
    assert!(public.contains("配分・負担の数値と説明の全文は［変更の詳細］"));
    for (_, v) in delta.iter() {
        assert!(public
            .replace(',', "")
            .contains(&mixed(v.as_rational(), true)));
    }
}

fn change(cancel: bool) -> Change {
    Change {
        recurring: None,
        settled: false,
        record: record("record"),
        no: no(1),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before: calculate(&input(), &members()).unwrap(),
        intent: if cancel {
            ChangeIntent::Cancel
        } else {
            ChangeIntent::Correct
        },
        reason: ReasonInput {
            preset: cancel.then_some(ReasonPreset::Mistake),
            text: if cancel {
                "誤り".into()
            } else {
                String::new()
            },
        },
    }
}

/// ja.json の文言（試験の中で、誤りの種類を見分けるため）。
fn ja_text(key: &str) -> String {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("../../presentation/locales/ja.json")).unwrap();
    all[key].as_str().unwrap().into()
}

#[test]
fn replaying_a_save_returns_the_first_draft_after_expiry_and_refuses_other_content() {
    let mut s = Drafts::default();
    let first = s
        .save(&key("s1"), None, input(), Some(change(false)), at(0))
        .unwrap();
    // 期限が切れたあとでも、同じ送信には一度目の下書きを返す。
    assert_eq!(
        s.save(
            &key("s1"),
            None,
            input(),
            Some(change(false)),
            at(86_400_001)
        )
        .unwrap(),
        first
    );
    assert!(s.save(&key("s1"), None, input(), None, at(2)).is_err());
    let mut changed = input();
    form_of(&mut changed).title = "別".into();
    assert!(s.save(&key("s1"), None, changed, None, at(2)).is_err());
}

#[test]
fn a_correction_without_any_change_is_refused_before_a_confirmation_is_issued() {
    let mut s = Drafts::default();
    let d = s
        .save(&key("s1"), None, input(), Some(change(false)), at(0))
        .unwrap();
    assert_eq!(
        s.prepare(d.guard(), &members(), at(1)).unwrap_err().text(),
        ja_text("change.unchanged")
    );
    assert_eq!(s.active_confirmation(at(1)), None);
}

#[test]
fn a_cancellation_commits_without_a_draft_and_reverses_the_current_effect() {
    let mut s = Drafts::default();
    let c = cancellation(&key("req"), change(true), at(7)).unwrap();
    let mut w = s.workspace().clone();
    w.restore_confirmation(c.clone());
    s = Drafts::from(w);
    let r = s
        .confirm(c.id().as_str(), c.guard(), at(8), record("unused"), ok)
        .unwrap();
    assert_eq!(r.record().as_str(), "record");
    assert_eq!(r.no(), Some(no(1)));
    let ReceiptKind::Changed { delta, .. } = &r.kind else {
        panic!("not a change")
    };
    let reversed: Vec<_> = delta
        .iter()
        .map(|(_, v)| mixed(v.as_rational(), true))
        .collect();
    assert_eq!(reversed, ["−666²⁄₃円", "＋333¹⁄₃円", "＋333¹⁄₃円"]);
}
