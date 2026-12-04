#![allow(clippy::unwrap_used, reason = "試験の入力と期待値は検証済みの型で作る")]
use roomshare_application::billing::flow::{DraftEditTarget, SkipSource};
use roomshare_application::billing::BillingKind;
use roomshare_application::draft::{ConfirmationId, DraftGuard, RequestKey};
use roomshare_application::ids::{InteractionId, SessionId};
use roomshare_application::record::flow::Entry;
use roomshare_application::record::Stage;
use roomshare_application::settlement::flow::PlanView;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::revision::Revision;
use roomshare_presentation::billing::route::BillingRoute as B;
use roomshare_presentation::error::Problem;
use roomshare_presentation::record::route::{BrowseRoute as E, DraftMutation, RecordRoute as R};
use roomshare_presentation::settlement::route::SettlementRoute as S;
use roomshare_presentation::{billing, history, record, settlement};
use serde_json::{json, Value};

const SID: &str = "AAAAAAAAAAAAAAAAAAAAAA";
fn sid() -> SessionId {
    SessionId::parse(SID).unwrap()
}
fn guard() -> DraftGuard {
    DraftGuard::new(RequestKey::parse(SID).unwrap(), Revision::new(1).unwrap())
}

#[test]
fn 会計の表示と入力と確定は対象と版とページを保って解析する() {
    let key = RecordKey::parse(SID).unwrap();
    for (code, kind, expected) in [
        ("v1:e:balances".into(), 3, R::Browse(E::Balances)),
        ("v1:e:history:2".into(), 3, R::Browse(E::History(2))),
        (
            "v1:e:event:receipt:2".into(),
            3,
            R::Browse(E::Event(ConfirmationId::restore("receipt"), 2)),
        ),
        (
            "v1:e:preview:receipt:3".into(),
            3,
            R::Browse(E::Preview("receipt".into(), 3)),
        ),
        (
            format!("v1:e:cancel_pick:{SID}"),
            3,
            R::Browse(E::CancelPick(sid())),
        ),
        (
            format!("v1:e:replace:{SID}"),
            3,
            R::Browse(E::Replace(sid())),
        ),
        (
            format!("v1:e:detail:{SID}:7:text:2"),
            3,
            R::Browse(E::Detail(Some(key.clone()), 2)),
        ),
        (
            format!("v1:e:detail:{SID}"),
            3,
            R::Browse(E::Detail(Some(key.clone()), 0)),
        ),
        ("v1:r:new".into(), 3, R::Prepare(Entry::New)),
        ("v1:r:adjust".into(), 3, R::Prepare(Entry::Adjustment(None))),
        (
            format!("v1:r:adjust:{SID}"),
            3,
            R::Prepare(Entry::Adjustment(Some(key.clone()))),
        ),
        ("v1:r:resume".into(), 3, R::Prepare(Entry::Resume)),
        (
            format!("v1:r:change:{SID}:correct"),
            3,
            R::Prepare(Entry::Change(key.clone(), ChangeIntent::Correct)),
        ),
        (
            format!("v1:r:change:{SID}:cancel"),
            3,
            R::Prepare(Entry::Change(key, ChangeIntent::Cancel)),
        ),
        (
            "v1:r:adjust:billing_1_2026-11".into(),
            3,
            R::Prepare(Entry::Adjustment(Some(
                RecordKey::parse("billing_1_2026-11").unwrap(),
            ))),
        ),
        (format!("v1:o:{SID}"), 3, R::Open(sid())),
        (format!("v1:m:{SID}"), 5, R::Submit(sid())),
        (
            format!("v1:u:discard:{SID}:1"),
            3,
            R::Mutate {
                action: DraftMutation::Discard,
                guard: guard(),
                request: None,
            },
        ),
        (
            format!("v1:u:replace:{SID}:1:18446744073709551615"),
            3,
            R::Mutate {
                action: DraftMutation::Replace,
                guard: guard(),
                request: InteractionId::parse("18446744073709551615"),
            },
        ),
        (
            "v1:u:confirm:receipt".into(),
            3,
            R::Confirm("receipt".into()),
        ),
    ] {
        assert_eq!(R::parse(&code, kind), expected, "{code}");
    }
    for (code, stage) in [
        ("basic", Stage::Basic),
        ("ratio", Stage::Ratio),
        ("amounts", Stage::Amounts),
        ("details", Stage::Details),
        ("reason", Stage::Reason),
    ] {
        assert_eq!(
            R::parse(&format!("v1:r:d:{SID}:1:{code}"), 3),
            R::Prepare(Entry::Known(guard(), stage))
        );
    }
}

#[test]
fn 会計は不正な版や非正規idや別種の入力を操作にしない() {
    for (code, kind, expected) in [
        (format!("v1:r:d:{SID}:0:basic"), 3, R::Unsupported),
        (format!("v1:r:d:{SID}:01:basic"), 3, R::Unsupported),
        (
            format!("v1:r:d:{SID}:18446744073709551616:basic"),
            3,
            R::Unsupported,
        ),
        (format!("v1:r:d:{SID}:1:unknown"), 3, R::Unsupported),
        (
            "v1:r:adjust:AAAAAAAAAAAAAAAAAAAAAB".into(),
            3,
            R::Unsupported,
        ),
        ("v1:r:adjust:billing_01_2026-11".into(), 3, R::Unsupported),
        ("v1:r:adjust:billing_1_2026-13".into(), 3, R::Unsupported),
        (format!("v1:u:replace:{SID}:1:01"), 3, R::InvalidMutation),
        (
            format!("v1:u:discard:{SID}:1:18446744073709551616"),
            3,
            R::InvalidMutation,
        ),
        (
            format!("v1:u:discard:{SID}:1:1:extra"),
            3,
            R::InvalidMutation,
        ),
        ("v1:u:discard:broken".into(), 3, R::InvalidMutation),
        ("v1:e:history:-1".into(), 3, R::Browse(E::Unsupported)),
        (format!("v1:m:{SID}"), 3, R::Unsupported),
        (format!("v1:o:{SID}"), 5, R::Unsupported),
        ("v1:r:new".into(), 5, R::Unsupported),
        ("v2:r:new".into(), 3, R::Unsupported),
    ] {
        assert_eq!(R::parse(&code, kind), expected, "{code}");
    }
}

#[test]
fn 定期支払いは対象月と入力段階と戻り元を保って解析する() {
    let no = BillingRuleNo::new(1).unwrap();
    let month = BillingMonth::parse("2026-11").unwrap();
    for (code, kind, expected) in [
        ("quit".into(), 3, B::Quit),
        ("list:2".into(), 3, B::List(2)),
        ("new".into(), 3, B::New),
        ("fixed".into(), 3, B::Kind(BillingKind::Fixed)),
        ("variable".into(), 3, B::Kind(BillingKind::Variable)),
        ("occurrences:1:2".into(), 3, B::Occurrences(no, 2)),
        (
            "occurrence:1:2026-11".into(),
            3,
            B::Occurrence(no, month, 0),
        ),
        (
            "occurrencetext:1:2026-11:3".into(),
            3,
            B::Occurrence(no, month, 3),
        ),
        (format!("amountopen:{SID}"), 3, B::AmountOpen(Ok(sid()))),
        (format!("o:{SID}"), 3, B::Open(Ok(sid()))),
        (format!("amountsubmit:{SID}"), 5, B::AmountSubmit(sid())),
        ("register:1:2026-11".into(), 3, B::Register(no, month)),
        (
            "skip:1:2026-11".into(),
            3,
            B::Skip(no, month, SkipSource::Request),
        ),
        (
            "skipdetail:1:2026-11".into(),
            3,
            B::Skip(no, month, SkipSource::Detail),
        ),
        (format!("skipconfirm:{SID}"), 3, B::SkipConfirm(sid())),
        ("detail:1".into(), 3, B::Detail(no, 0)),
        ("detailtext:1:2".into(), 3, B::Detail(no, 2)),
        ("end:1".into(), 3, B::End(no)),
        (format!("create:{SID}"), 3, B::Create(sid())),
        (format!("end_confirm:{SID}"), 3, B::EndConfirm(sid())),
        (format!("discard:{SID}"), 3, B::Discard(sid())),
        (format!("endtext:{SID}:2"), 3, B::EndPage(sid(), 2)),
        (format!("previewtext:{SID}:3"), 3, B::PreviewPage(sid(), 3)),
        (
            format!("schedule:{SID}"),
            3,
            B::Resume(sid(), DraftEditTarget::Schedule),
        ),
        (
            format!("resume:{SID}"),
            3,
            B::Resume(sid(), DraftEditTarget::People),
        ),
        (
            format!("people:{SID}"),
            3,
            B::Resume(sid(), DraftEditTarget::People),
        ),
        (format!("m:{SID}"), 5, B::Submit(sid())),
    ] {
        assert_eq!(
            B::parse(&format!("v1:b:{code}"), kind),
            Ok(expected),
            "{code}"
        );
    }
}

#[test]
fn 定期支払いは壊れた起動を即時拒否として区別し月やページが不正な操作を拒否する() {
    let error = Problem::Ui("下書きが変更・終了したか、期限が切れています。");
    // 起動の分類を保つことで、不正なIDでも遅延応答に切り替えない。
    for (code, kind, expected) in [
        ("v1:b:o:broken".into(), 3, Ok(B::Open(Err(error)))),
        (
            "v1:b:amountopen:broken".into(),
            3,
            Ok(B::AmountOpen(Err(error))),
        ),
        ("v1:b:detail:0".into(), 3, Err(error)),
        ("v1:b:register:1:2026-13".into(), 3, Err(error)),
        ("v1:b:occurrences:1:-1".into(), 3, Err(error)),
        ("v1:b:occurrencetext:1:2026-11:bad".into(), 3, Err(error)),
        (format!("v1:b:m:{SID}"), 3, Err(error)),
        (format!("v1:b:amountsubmit:{SID}"), 3, Err(error)),
        (format!("v1:b:o:{SID}"), 5, Err(error)),
        ("v1:b:unknown".into(), 3, Err(error)),
    ] {
        assert_eq!(B::parse(&code, kind), expected, "{code}");
    }
}

#[test]
fn 精算は案と表示ページを保ち未知操作を閲覧可否の照合へ渡す() {
    for (code, expected) in [
        ("new".into(), S::New),
        (format!("result:{SID}:2"), S::Result(sid(), 2)),
        (format!("result:{SID}"), S::Result(sid(), 0)),
        (format!("confirm:{SID}"), S::Confirm(sid())),
        (format!("discard:{SID}"), S::Discard(sid())),
        (format!("recalculate:{SID}"), S::Recalculate(sid())),
        (
            format!("preview:{SID}:3"),
            S::View(sid(), Some(PlanView::Preview), 3),
        ),
        (
            format!("targets:{SID}:4"),
            S::View(sid(), Some(PlanView::Targets), 4),
        ),
        (
            format!("targets:{SID}:bad"),
            S::View(sid(), Some(PlanView::Targets), 0),
        ),
        (format!("unknown:{SID}"), S::View(sid(), None, 0)),
    ] {
        assert_eq!(S::parse(&code), Ok(expected), "{code}");
    }
    for code in ["", "result:", "confirm:broken", "new:broken"] {
        assert_eq!(
            S::parse(code),
            Err(Problem::Ui(
                "この操作には対応していません。/menu から開いてください。"
            ))
        );
    }
}

#[test]
fn 選択メニューは閲覧先だけを許し履歴の請求なし識別子を正規化する() {
    for (menu, value, expected) in [
        ("v1:b:list:pick", "v1:b:detail:1", Some("v1:b:detail:1")),
        (
            "v1:b:detail:pick",
            "v1:e:detail:billing_1_2026-11",
            Some("v1:e:detail:billing_1_2026-11"),
        ),
        (
            "v1:b:detail:pick",
            "v1:b:occurrence:1:2026-11",
            Some("v1:b:occurrence:1:2026-11"),
        ),
        (
            "v1:b:occurrences:pick",
            "v1:b:occurrence:1:2026-11",
            Some("v1:b:occurrence:1:2026-11"),
        ),
        (
            "v1:t:list:pick",
            "v1:t:detail:T-AAAAAAAAAAAAAAAAAAAAAA:0",
            Some("v1:t:detail:T-AAAAAAAAAAAAAAAAAAAAAA:0"),
        ),
        ("v1:t:history:pick", "v1:t:from:1", Some("v1:t:from:1")),
        (
            "v1:e:history:pick",
            "v1:e:detail:record:1",
            Some("v1:e:detail:record:1"),
        ),
        (
            "v1:e:history:pick",
            "v1:s:result:AAAAAAAAAAAAAAAAAAAAAA:0",
            Some("v1:s:result:AAAAAAAAAAAAAAAAAAAAAA:0"),
        ),
        (
            "v1:e:history:pick",
            "v1:b:occurrence:1:2026-11:1",
            Some("v1:b:occurrence:1:2026-11"),
        ),
        (
            "v1:e:history:pick",
            "v1:b:occurrence:1:2026-11:10",
            Some("v1:b:occurrence:1:2026-11"),
        ),
        ("v1:b:list:pick", "v1:b:detail:01", None),
        ("v1:e:history:pick", "v1:b:occurrence:1:2026-11:0", None),
        ("v1:e:history:pick", "v1:b:occurrence:1:2026-11:11", None),
        ("v1:e:history:pick", "v1:b:occurrence:1:2026-11:01", None),
        ("v1:e:history:pick", "v1:b:occurrence:1:2026-13", None),
        ("v1:t:history:pick", "v1:t:from:01", None),
        (
            "v1:t:list:pick",
            "v1:t:detail:T-AAAAAAAAAAAAAAAAAAAAAB:0",
            None,
        ),
        ("unknown", "v1:e:detail:record:1", None),
    ] {
        assert_eq!(
            history::selection(&json!({"custom_id":menu,"values":[value]})),
            expected.map(str::to_string),
            "{menu}: {value}"
        );
    }
    for data in [
        json!({}),
        json!({"custom_id":"v1:e:history:pick"}),
        json!({"custom_id":"v1:e:history:pick","values":[]}),
        json!({"custom_id":"v1:e:history:pick","values":["v1:e:detail:record:1","v1:e:detail:record:2"]}),
        json!({"custom_id":"v1:e:history:pick","values":[1]}),
        json!({"custom_id":"v1:e:history:pick","values":["非ASCII"]}),
        json!({"custom_id":"v1:e:history:pick","values":["x".repeat(101)]}),
    ] {
        assert_eq!(history::selection(&data), None, "{data}");
    }
}

#[test]
fn どの履歴メニューも値から確定やフォーム送信へ飛ばせない() {
    for menu in [
        "v1:b:list:pick",
        "v1:b:detail:pick",
        "v1:b:occurrences:pick",
        "v1:t:list:pick",
        "v1:t:history:pick",
        "v1:e:history:pick",
    ] {
        for route in [
            format!("v1:u:confirm:{SID}"),
            format!("v1:u:discard:{SID}:1"),
            format!("v1:b:create:{SID}"),
            format!("v1:b:skipconfirm:{SID}"),
            format!("v1:s:confirm:{SID}"),
            format!("v1:m:{SID}"),
            "v1:r:new".into(),
        ] {
            assert_eq!(
                history::selection(&json!({"custom_id":menu,"values":[route]})),
                None,
                "{menu}: {route}"
            );
        }
    }
}

#[test]
fn 定期支払いの失敗は送信先ではなく同じフォームの起動先を再確認に出す() {
    for (id, retry) in [
        (format!("v1:b:m:{SID}"), format!("v1:b:o:{SID}")),
        (
            format!("v1:b:amountsubmit:{SID}"),
            format!("v1:b:amountopen:{SID}"),
        ),
        ("v1:b:detail:1".into(), "v1:b:detail:1".into()),
    ] {
        assert_eq!(
            billing::problem_screen(&id, "保存できませんでした"),
            json!({
                "content":"","embeds":[{"title":"⚠️ エラー","description":"保存できませんでした","color":0xEF4444}],
                "components":[{"type":1,"components":[
                    {"type":2,"style":2,"label":"結果を再確認","custom_id":retry},
                    {"type":2,"style":2,"label":"定期支払いに戻る","custom_id":"v1:b:list:0"}
                ]}],"allowed_mentions":{"parse":[]}
            })
        );
    }
}

#[test]
fn 精算の失敗は確定と結果表示だけに同じ案への再確認を示す() {
    for (route, buttons) in [
        (
            format!("confirm:{SID}"),
            vec![
                json!({"type":2,"style":1,"label":"再計算","custom_id":"v1:s:new"}),
                json!({"type":2,"style":2,"label":"結果を再確認","custom_id":format!("v1:s:confirm:{SID}")}),
            ],
        ),
        (
            format!("result:{SID}:2"),
            vec![
                json!({"type":2,"style":1,"label":"再計算","custom_id":"v1:s:new"}),
                json!({"type":2,"style":2,"label":"結果を再確認","custom_id":format!("v1:s:result:{SID}:2")}),
            ],
        ),
        (
            "new".into(),
            vec![json!({"type":2,"style":1,"label":"再計算","custom_id":"v1:s:new"})],
        ),
    ] {
        assert_eq!(
            settlement::problem_screen(&route, "読み直してください"),
            json!({"content":"","embeds":[{"title":"⚠️ エラー","description":"読み直してください","color":0xEF4444}],"components":[{"type":1,"components":buttons},{"type":1,"components":[{"type":2,"style":2,"label":"会計メニューに戻る","custom_id":"v1:n:account"}]}],"allowed_mentions":{"parse":[]}})
        );
    }
}

#[test]
fn 下書き操作の再確認は元の要求idを保ち確定も同じ確認を照会する() {
    let retry = record::route::mutation_retry_id(DraftMutation::Replace, &guard(), "123");
    let screen = json!({"content":"保存できませんでした","embeds":[],"components":[{"type":1,"components":[{"type":2,"style":2,"label":"結果を再確認","custom_id":format!("v1:u:replace:{SID}:1:123")},{"type":2,"style":2,"label":"共通メニューに戻る","custom_id":"v1:n:home"}]}],"allowed_mentions":{"parse":[]}});
    assert_eq!(record::recheck("保存できませんでした", &retry), screen);
    let mut expected: Value = screen;
    expected["content"] = json!("準備が時間内に終わりませんでした。再確認してください。");
    assert_eq!(record::recheck_timeout(&retry), expected);
    expected["content"] = json!("保存できませんでした");
    expected["components"][0]["components"][0]["custom_id"] = json!(format!("v1:u:confirm:{SID}"));
    assert_eq!(
        record::confirm_recheck("保存できませんでした", SID),
        expected
    );
}

#[test]
fn 定期支払いの書込みと公開精算の閲覧は操作元の条件を保つ() {
    for (route, kind, expected) in [
        ("v1:b:create:broken", 3, true),
        ("v1:b:end_confirm:broken", 3, true),
        ("v1:b:discard:broken", 3, true),
        ("v1:b:skipconfirm:broken", 3, true),
        ("v1:b:register:1:2026-11", 3, false),
        ("v1:b:create:broken", 5, false),
    ] {
        assert_eq!(billing::route::requires_owned(route, kind), expected);
    }
    for (route, expected) in [
        ("result:broken", true),
        ("confirm:broken", false),
        ("new", false),
    ] {
        assert_eq!(settlement::route::is_public(route), expected);
    }
}
