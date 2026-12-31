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
use roomshare_presentation::discord::route::{
    MenuRoute, RouteInput, RouteInteractionKind, RouteParseError,
};
use roomshare_presentation::record::route::{
    confirm_id, intercept_billing_draft, mutation_id, open_id, prepare_id, submit_id,
    BrowseRoute as E, DraftMutation, MutationInput, RecordDetailView, RecordRoute as R,
};
use roomshare_presentation::settlement::route::{SettlementRoute as S, SettlementViewAction};
use roomshare_presentation::{billing, history, record, settlement};
use serde_json::{json, Value};
use RouteInput::{Malformed, Valid};
use RouteInteractionKind::{MessageComponent, ModalSubmit};
use RouteParseError::{MalformedArguments, Unsupported};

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
        (
            "v1:e:balances".into(),
            MessageComponent,
            R::Browse(Ok(E::Balances)),
        ),
        (
            "v1:e:history:2".into(),
            MessageComponent,
            R::Browse(Ok(E::History(2))),
        ),
        (
            "v1:e:event:receipt:2".into(),
            MessageComponent,
            R::Browse(Ok(E::Event(
                Valid(ConfirmationId::restore("receipt").unwrap()),
                2,
            ))),
        ),
        (
            "v1:e:preview:receipt:3".into(),
            MessageComponent,
            R::Browse(Ok(E::Preview(
                Valid(ConfirmationId::restore("receipt").unwrap()),
                3,
            ))),
        ),
        (
            format!("v1:e:cancel_pick:{SID}"),
            MessageComponent,
            R::Browse(Ok(E::CancelPick(sid()))),
        ),
        (
            format!("v1:e:replace:{SID}"),
            MessageComponent,
            R::Browse(Ok(E::Replace(sid()))),
        ),
        (
            format!("v1:e:detail:{SID}:7:text:2"),
            MessageComponent,
            R::Browse(Ok(E::detail(&key, RecordDetailView::Text(2)))),
        ),
        (
            format!("v1:e:detail:{SID}"),
            MessageComponent,
            R::Browse(Ok(E::detail(&key, RecordDetailView::Top))),
        ),
        ("v1:r:new".into(), MessageComponent, R::Prepare(Entry::New)),
        (
            "v1:r:adjust".into(),
            MessageComponent,
            R::Prepare(Entry::Adjustment(None)),
        ),
        (
            format!("v1:r:adjust:{SID}"),
            MessageComponent,
            R::Prepare(Entry::Adjustment(Some(key.clone()))),
        ),
        (
            "v1:r:resume".into(),
            MessageComponent,
            R::Prepare(Entry::Resume),
        ),
        (
            format!("v1:r:change:{SID}:correct"),
            MessageComponent,
            R::Prepare(Entry::Change(key.clone(), ChangeIntent::Correct)),
        ),
        (
            format!("v1:r:change:{SID}:cancel"),
            MessageComponent,
            R::Prepare(Entry::Change(key, ChangeIntent::Cancel)),
        ),
        (
            "v1:r:adjust:billing_1_2026-11".into(),
            MessageComponent,
            R::Prepare(Entry::Adjustment(Some(
                RecordKey::parse("billing_1_2026-11").unwrap(),
            ))),
        ),
        (format!("v1:o:{SID}"), MessageComponent, R::Open(sid())),
        (format!("v1:m:{SID}"), ModalSubmit, R::Submit(sid())),
        (
            format!("v1:u:discard:{SID}:1"),
            MessageComponent,
            R::Mutate {
                action: DraftMutation::Discard,
                input: Valid(MutationInput {
                    guard: guard(),
                    request: None,
                }),
            },
        ),
        (
            format!("v1:u:replace:{SID}:1:18446744073709551615"),
            MessageComponent,
            R::Mutate {
                action: DraftMutation::Replace,
                input: Valid(MutationInput {
                    guard: guard(),
                    request: InteractionId::parse("18446744073709551615"),
                }),
            },
        ),
        (
            "v1:u:confirm:receipt".into(),
            MessageComponent,
            R::Confirm(Valid(ConfirmationId::restore("receipt").unwrap())),
        ),
    ] {
        assert_eq!(R::parse(&code, kind), Ok(expected), "{code}");
    }
    for (code, stage) in [
        ("basic", Stage::Basic),
        ("conditions", Stage::Conditions),
        ("ratio", Stage::Ratio),
        ("amounts", Stage::Amounts),
        ("details", Stage::Details),
        ("reason", Stage::Reason),
    ] {
        assert_eq!(
            R::parse(&format!("v1:r:d:{SID}:1:{code}"), MessageComponent),
            Ok(R::Prepare(Entry::Known(guard(), stage)))
        );
    }
}

#[test]
fn 会計の識別子は決まった文字列になり読むと元の値に戻る() {
    let key = RecordKey::parse(SID).unwrap();
    let cid = || ConfirmationId::restore("receipt").unwrap();
    let malformed = || Malformed {
        raw: "ab\u{7f}c".into(),
    };
    for (route, id) in [
        (E::Balances, "v1:e:balances".into()),
        (E::History(2), "v1:e:history:2".into()),
        (E::event(&cid(), 2), "v1:e:event:receipt:2".into()),
        (E::Event(malformed(), 2), "v1:e:event:ab\u{7f}c:2".into()),
        (E::preview(&cid(), 3), "v1:e:preview:receipt:3".into()),
        (E::CancelPick(sid()), format!("v1:e:cancel_pick:{SID}")),
        (E::Replace(sid()), format!("v1:e:replace:{SID}")),
        (
            E::detail(&key, RecordDetailView::Top),
            format!("v1:e:detail:{SID}"),
        ),
        (
            E::detail(&key, RecordDetailView::HistoryRow(7)),
            format!("v1:e:detail:{SID}:7"),
        ),
        (
            E::detail(&key, RecordDetailView::Text(0)),
            format!("v1:e:detail:{SID}:text:0"),
        ),
        (
            E::detail(&key, RecordDetailView::Text(2)),
            format!("v1:e:detail:{SID}:text:2"),
        ),
    ] {
        assert_eq!(route.custom_id(), id);
        assert_eq!(R::parse(&id, MessageComponent), Ok(R::Browse(Ok(route))));
    }
    let mutation = |request| MutationInput {
        guard: guard(),
        request,
    };
    for (made, id, kind, route) in [
        (
            open_id(&sid()),
            format!("v1:o:{SID}"),
            MessageComponent,
            R::Open(sid()),
        ),
        (
            submit_id(&sid()),
            format!("v1:m:{SID}"),
            ModalSubmit,
            R::Submit(sid()),
        ),
        (
            confirm_id(&Valid(cid())),
            "v1:u:confirm:receipt".into(),
            MessageComponent,
            R::Confirm(Valid(cid())),
        ),
        (
            confirm_id(&malformed()),
            "v1:u:confirm:ab\u{7f}c".into(),
            MessageComponent,
            R::Confirm(malformed()),
        ),
        (
            mutation_id(DraftMutation::Replace, &mutation(None)),
            format!("v1:u:replace:{SID}:1"),
            MessageComponent,
            R::Mutate {
                action: DraftMutation::Replace,
                input: Valid(mutation(None)),
            },
        ),
        (
            mutation_id(
                DraftMutation::Discard,
                &mutation(InteractionId::parse("123")),
            ),
            format!("v1:u:discard:{SID}:1:123"),
            MessageComponent,
            R::Mutate {
                action: DraftMutation::Discard,
                input: Valid(mutation(InteractionId::parse("123"))),
            },
        ),
    ] {
        assert_eq!(made, id);
        assert_eq!(R::parse(&id, kind), Ok(route));
    }
}

#[test]
fn 入力の準備の識別子は元に戻り取消だけが定期支払いの下書きを確かめない() {
    let key = || RecordKey::parse(SID).unwrap();
    for (entry, id, intercepted) in [
        (Entry::New, "v1:r:new".into(), true),
        (Entry::Adjustment(None), "v1:r:adjust".into(), true),
        (
            Entry::Adjustment(Some(key())),
            format!("v1:r:adjust:{SID}"),
            true,
        ),
        (
            Entry::Change(key(), ChangeIntent::Correct),
            format!("v1:r:change:{SID}:correct"),
            true,
        ),
        (
            Entry::Change(key(), ChangeIntent::Cancel),
            format!("v1:r:change:{SID}:cancel"),
            false,
        ),
        (Entry::Resume, "v1:r:resume".into(), true),
        (
            Entry::Known(guard(), Stage::Basic),
            format!("v1:r:d:{SID}:1:basic"),
            true,
        ),
        (
            Entry::Known(guard(), Stage::Ratio),
            format!("v1:r:d:{SID}:1:ratio"),
            true,
        ),
        (
            Entry::Known(guard(), Stage::Amounts),
            format!("v1:r:d:{SID}:1:amounts"),
            true,
        ),
        (
            Entry::Known(guard(), Stage::Details),
            format!("v1:r:d:{SID}:1:details"),
            true,
        ),
        (
            Entry::Known(guard(), Stage::Reason),
            format!("v1:r:d:{SID}:1:reason"),
            true,
        ),
    ] {
        assert_eq!(prepare_id(&entry), id);
        assert_eq!(R::parse(&id, MessageComponent), Ok(R::Prepare(entry)));
        assert_eq!(intercept_billing_draft(&id), intercepted, "{id}");
    }
    assert!(intercept_billing_draft("v1:r:broken"));
    assert!(!intercept_billing_draft("v1:r:broken:cancel"));
}

#[test]
fn 会計は不正な版や非正規idや別種の入力を操作にしない() {
    for (code, kind, expected) in [
        (
            format!("v1:r:d:{SID}:0:basic"),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            format!("v1:r:d:{SID}:01:basic"),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            format!("v1:r:d:{SID}:18446744073709551616:basic"),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            format!("v1:r:d:{SID}:1:unknown"),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            "v1:r:adjust:AAAAAAAAAAAAAAAAAAAAAB".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            "v1:r:adjust:billing_01_2026-11".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            "v1:r:adjust:billing_1_2026-13".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            format!("v1:u:replace:{SID}:1:01"),
            MessageComponent,
            Ok(R::Mutate {
                action: DraftMutation::Replace,
                input: RouteInput::Malformed {
                    raw: format!("{SID}:1:01"),
                },
            }),
        ),
        (
            format!("v1:u:discard:{SID}:1:18446744073709551616"),
            MessageComponent,
            Ok(R::Mutate {
                action: DraftMutation::Discard,
                input: RouteInput::Malformed {
                    raw: format!("{SID}:1:18446744073709551616"),
                },
            }),
        ),
        (
            format!("v1:u:discard:{SID}:1:1:extra"),
            MessageComponent,
            Ok(R::Mutate {
                action: DraftMutation::Discard,
                input: RouteInput::Malformed {
                    raw: format!("{SID}:1:1:extra"),
                },
            }),
        ),
        (
            "v1:u:discard:broken".into(),
            MessageComponent,
            Ok(R::Mutate {
                action: DraftMutation::Discard,
                input: RouteInput::Malformed {
                    raw: "broken".into(),
                },
            }),
        ),
        (
            "v1:e:history:-1".into(),
            MessageComponent,
            Ok(R::Browse(Err(MalformedArguments))),
        ),
        (format!("v1:m:{SID}"), MessageComponent, Err(Unsupported)),
        (format!("v1:o:{SID}"), ModalSubmit, Err(Unsupported)),
        ("v1:r:new".into(), ModalSubmit, Err(Unsupported)),
        ("v2:r:new".into(), MessageComponent, Err(Unsupported)),
    ] {
        assert_eq!(R::parse(&code, kind), expected, "{code}");
    }
}

#[test]
fn 会計の読めない識別子は照合先と元の入力を保つ() {
    for (code, expected) in [
        (
            "v1:e:event:bad id:2".to_string(),
            R::Browse(Ok(E::Event(
                RouteInput::Malformed {
                    raw: "bad id".into(),
                },
                2,
            ))),
        ),
        (
            "v1:e:preview::3".to_string(),
            R::Browse(Ok(E::Preview(RouteInput::Malformed { raw: "".into() }, 3))),
        ),
        (
            format!("v1:e:detail:{}:text:2", "a".repeat(65)),
            R::Browse(Ok(E::Detail(
                RouteInput::Malformed {
                    raw: "a".repeat(65),
                },
                RecordDetailView::Text(2),
            ))),
        ),
        (
            "v1:u:confirm:bad id".to_string(),
            R::Confirm(RouteInput::Malformed {
                raw: "bad id".into(),
            }),
        ),
    ] {
        assert_eq!(R::parse(&code, MessageComponent), Ok(expected), "{code}");
    }
}

#[test]
fn 会計の閲覧の解析失敗は閲覧経路の内側に残す() {
    for (code, expected) in [
        ("v1:e:unknown", Unsupported),
        ("v1:e:event:receipt:bad", MalformedArguments),
        ("v1:e:preview:receipt:bad", MalformedArguments),
        ("v1:e:cancel_pick:broken", MalformedArguments),
        ("v1:e:replace:broken", MalformedArguments),
        ("v1:e:detail:", MalformedArguments),
    ] {
        assert_eq!(
            R::parse(code, MessageComponent),
            Ok(R::Browse(Err(expected))),
            "{code}"
        );
    }
}

#[test]
fn ボタンとフォーム送信だけをルートの操作種別にする() {
    for (raw, expected) in [
        (3, Ok(MessageComponent)),
        (5, Ok(ModalSubmit)),
        (0, Err(Unsupported)),
        (1, Err(Unsupported)),
        (2, Err(Unsupported)),
        (4, Err(Unsupported)),
        (u64::MAX, Err(Unsupported)),
    ] {
        assert_eq!(RouteInteractionKind::parse(raw), expected, "{raw}");
    }
}

#[test]
fn 定期支払いの識別子は決まった文字列になり対象月と入力段階と戻り元を保って読める() {
    let no = BillingRuleNo::new(1).unwrap();
    let month = BillingMonth::parse("2026-11").unwrap();
    for (code, kind, expected) in [
        ("quit".into(), MessageComponent, B::Quit),
        ("list:2".into(), MessageComponent, B::List(2)),
        ("new".into(), MessageComponent, B::New),
        (
            "fixed".into(),
            MessageComponent,
            B::Kind(BillingKind::Fixed),
        ),
        (
            "variable".into(),
            MessageComponent,
            B::Kind(BillingKind::Variable),
        ),
        (
            "occurrences:1:2".into(),
            MessageComponent,
            B::Occurrences(no, 2),
        ),
        (
            "occurrence:1:2026-11".into(),
            MessageComponent,
            B::Occurrence(no, month, None),
        ),
        (
            "occurrencetext:1:2026-11:3".into(),
            MessageComponent,
            B::Occurrence(no, month, Some(3)),
        ),
        (
            format!("amountopen:{SID}"),
            MessageComponent,
            B::AmountOpen(Valid(sid())),
        ),
        (format!("o:{SID}"), MessageComponent, B::Open(Valid(sid()))),
        (
            format!("amountsubmit:{SID}"),
            ModalSubmit,
            B::AmountSubmit(Valid(sid())),
        ),
        (
            "register:1:2026-11".into(),
            MessageComponent,
            B::Register(no, month),
        ),
        (
            "skip:1:2026-11".into(),
            MessageComponent,
            B::Skip(no, month, SkipSource::Request),
        ),
        (
            "skipdetail:1:2026-11".into(),
            MessageComponent,
            B::Skip(no, month, SkipSource::Detail),
        ),
        (
            format!("skipconfirm:{SID}"),
            MessageComponent,
            B::SkipConfirm(Valid(sid())),
        ),
        ("detail:1".into(), MessageComponent, B::Detail(no, None)),
        (
            "detailtext:1:2".into(),
            MessageComponent,
            B::Detail(no, Some(2)),
        ),
        ("end:1".into(), MessageComponent, B::End(no)),
        (
            format!("create:{SID}"),
            MessageComponent,
            B::Create(Valid(sid())),
        ),
        (
            format!("end_confirm:{SID}"),
            MessageComponent,
            B::EndConfirm(Valid(sid())),
        ),
        (
            format!("discard:{SID}"),
            MessageComponent,
            B::Discard(Valid(sid())),
        ),
        (
            format!("endtext:{SID}:2"),
            MessageComponent,
            B::EndPage(sid(), 2),
        ),
        (
            format!("previewtext:{SID}:3"),
            MessageComponent,
            B::PreviewPage(sid(), 3),
        ),
        (
            format!("schedule:{SID}"),
            MessageComponent,
            B::Edit(sid(), DraftEditTarget::Schedule),
        ),
        (format!("resume:{SID}"), MessageComponent, B::Resume(sid())),
        (
            format!("people:{SID}"),
            MessageComponent,
            B::Edit(sid(), DraftEditTarget::People),
        ),
        (format!("m:{SID}"), ModalSubmit, B::Submit(Valid(sid()))),
        (
            "create:broken".into(),
            MessageComponent,
            B::Create(Malformed {
                raw: "broken".into(),
            }),
        ),
        (
            "m:broken".into(),
            ModalSubmit,
            B::Submit(Malformed {
                raw: "broken".into(),
            }),
        ),
    ] {
        assert_eq!(expected.custom_id(), format!("v1:b:{code}"));
        assert_eq!(
            B::parse(&format!("v1:b:{code}"), kind),
            Ok(expected),
            "{code}"
        );
    }
}

#[test]
fn 定期支払いは壊れた起動を即時拒否として区別し月やページが不正な操作を拒否する() {
    for (code, kind, expected) in [
        (
            "v1:b:o:broken".into(),
            MessageComponent,
            Ok(B::Open(RouteInput::Malformed {
                raw: "broken".into(),
            })),
        ),
        (
            "v1:b:amountopen:broken".into(),
            MessageComponent,
            Ok(B::AmountOpen(RouteInput::Malformed {
                raw: "broken".into(),
            })),
        ),
        (
            "v1:b:detail:0".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            "v1:b:register:1:2026-13".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            "v1:b:occurrences:1:-1".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (
            "v1:b:occurrencetext:1:2026-11:bad".into(),
            MessageComponent,
            Err(MalformedArguments),
        ),
        (format!("v1:b:m:{SID}"), MessageComponent, Err(Unsupported)),
        (
            format!("v1:b:amountsubmit:{SID}"),
            MessageComponent,
            Err(Unsupported),
        ),
        (format!("v1:b:o:{SID}"), ModalSubmit, Err(Unsupported)),
        ("v1:b:unknown".into(), MessageComponent, Err(Unsupported)),
    ] {
        assert_eq!(B::parse(&code, kind), expected, "{code}");
    }
}

#[test]
fn 精算は案と表示ページを保ち未知操作を閲覧可否の照合へ渡す() {
    for (code, expected) in [
        ("new".into(), S::New),
        (format!("result:{SID}:2"), S::result(&sid(), 2)),
        (format!("result:{SID}"), S::result(&sid(), 0)),
        (format!("confirm:{SID}"), S::confirm(&sid())),
        (format!("discard:{SID}"), S::Discard(sid())),
        (format!("recalculate:{SID}"), S::Recalculate(sid())),
        (
            format!("preview:{SID}:3"),
            S::View(sid(), SettlementViewAction::Known(PlanView::Preview), 3),
        ),
        (
            format!("targets:{SID}:4"),
            S::View(sid(), SettlementViewAction::Known(PlanView::Targets), 4),
        ),
        (
            format!("targets:{SID}:bad"),
            S::View(sid(), SettlementViewAction::Known(PlanView::Targets), 0),
        ),
        (
            format!("unknown:{SID}"),
            S::View(
                sid(),
                SettlementViewAction::Unsupported("unknown".into()),
                0,
            ),
        ),
        ("result:".into(), S::Result(Malformed { raw: "".into() }, 0)),
        (
            "result:broken:2".into(),
            S::Result(
                Malformed {
                    raw: "broken".into(),
                },
                2,
            ),
        ),
        (
            "confirm:broken".into(),
            S::Confirm(Malformed {
                raw: "broken".into(),
            }),
        ),
    ] {
        assert_eq!(S::parse(&code), Ok(expected), "{code}");
    }
    for (code, expected) in [
        ("", Unsupported),
        ("new:broken", Unsupported),
        ("unknown:broken", Unsupported),
        ("result", MalformedArguments),
        ("preview", MalformedArguments),
        ("confirm", MalformedArguments),
        ("discard:broken", MalformedArguments),
        ("recalculate:broken", MalformedArguments),
        ("preview:broken", MalformedArguments),
        ("targets:broken", MalformedArguments),
    ] {
        assert_eq!(S::parse(code), Err(expected), "{code}");
    }
}

#[test]
fn 精算とメニューの識別子は決まった文字列になり読むと元の値に戻る() {
    let view = |action, page| S::View(sid(), action, page);
    for (route, id) in [
        (S::New, "v1:s:new".into()),
        (S::result(&sid(), 0), format!("v1:s:result:{SID}:0")),
        (S::result(&sid(), 2), format!("v1:s:result:{SID}:2")),
        (
            S::Result(
                Malformed {
                    raw: "broken".into(),
                },
                2,
            ),
            "v1:s:result:broken:2".into(),
        ),
        (S::confirm(&sid()), format!("v1:s:confirm:{SID}")),
        (
            S::Confirm(Malformed {
                raw: "broken".into(),
            }),
            "v1:s:confirm:broken".into(),
        ),
        (S::Discard(sid()), format!("v1:s:discard:{SID}")),
        (S::Recalculate(sid()), format!("v1:s:recalculate:{SID}")),
        (
            view(SettlementViewAction::Known(PlanView::Preview), 3),
            format!("v1:s:preview:{SID}:3"),
        ),
        (
            view(SettlementViewAction::Known(PlanView::Targets), 0),
            format!("v1:s:targets:{SID}:0"),
        ),
        (
            view(SettlementViewAction::Unsupported("unknown".into()), 1),
            format!("v1:s:unknown:{SID}:1"),
        ),
    ] {
        assert_eq!(route.custom_id(), id);
        assert_eq!(S::parse(id.strip_prefix("v1:s:").unwrap()), Ok(route));
    }
    for (route, id) in [
        (MenuRoute::Home, "v1:n:home"),
        (MenuRoute::Account, "v1:n:account"),
        (MenuRoute::Temporary, "v1:n:temporary"),
    ] {
        assert_eq!(route.custom_id(), id);
        assert_eq!(MenuRoute::parse(id), Some(route));
    }
    assert_eq!(MenuRoute::parse("v1:n:unknown"), None);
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
        ("v1:b:m:broken".into(), "v1:b:o:broken".into()),
        (
            "v1:b:amountsubmit:broken".into(),
            "v1:b:amountopen:broken".into(),
        ),
        ("v1:b:detail:1".into(), "v1:b:detail:1".into()),
        ("v1:b:unknown".into(), "v1:b:unknown".into()),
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
            format!("result:{SID}"),
            vec![
                json!({"type":2,"style":1,"label":"再計算","custom_id":"v1:s:new"}),
                json!({"type":2,"style":2,"label":"結果を再確認","custom_id":format!("v1:s:result:{SID}:0")}),
            ],
        ),
        (
            "result:broken:2".into(),
            vec![
                json!({"type":2,"style":1,"label":"再計算","custom_id":"v1:s:new"}),
                json!({"type":2,"style":2,"label":"結果を再確認","custom_id":"v1:s:result:broken:2"}),
            ],
        ),
        (
            "new".into(),
            vec![json!({"type":2,"style":1,"label":"再計算","custom_id":"v1:s:new"})],
        ),
    ] {
        assert_eq!(
            settlement::problem_screen(&S::parse(&route), "読み直してください"),
            json!({"content":"","embeds":[{"title":"⚠️ エラー","description":"読み直してください","color":0xEF4444}],"components":[{"type":1,"components":buttons},{"type":1,"components":[{"type":2,"style":2,"label":"会計メニューに戻る","custom_id":"v1:n:account"}]}],"allowed_mentions":{"parse":[]}})
        );
    }
}

#[test]
fn 下書き操作の再確認は元の要求idを保ち確定も同じ確認を照会する() {
    let retry = mutation_id(
        DraftMutation::Replace,
        &MutationInput {
            guard: guard(),
            request: InteractionId::parse("123"),
        },
    );
    let screen = json!({"content":"保存できませんでした","embeds":[],"components":[{"type":1,"components":[{"type":2,"style":2,"label":"結果を再確認","custom_id":format!("v1:u:replace:{SID}:1:123")},{"type":2,"style":2,"label":"共通メニューに戻る","custom_id":"v1:n:home"}]}],"allowed_mentions":{"parse":[]}});
    assert_eq!(record::recheck("保存できませんでした", &retry), screen);
    let mut expected: Value = screen;
    expected["content"] = json!("準備が時間内に終わりませんでした。再確認してください。");
    assert_eq!(record::recheck_timeout(&retry), expected);
    expected["content"] = json!("保存できませんでした");
    expected["components"][0]["components"][0]["custom_id"] = json!(format!("v1:u:confirm:{SID}"));
    assert_eq!(
        record::confirm_recheck(
            "保存できませんでした",
            &Valid(ConfirmationId::restore(SID).unwrap())
        ),
        expected
    );
}

#[test]
fn 定期支払いの書込みと公開精算の閲覧は操作元の条件を保つ() {
    for (route, kind, expected) in [
        ("v1:b:create:broken", MessageComponent, true),
        ("v1:b:end_confirm:broken", MessageComponent, true),
        ("v1:b:discard:broken", MessageComponent, true),
        ("v1:b:skipconfirm:broken", MessageComponent, true),
        ("v1:b:create", MessageComponent, false),
        ("v1:b:register:1:2026-11", MessageComponent, false),
        ("v1:b:create:broken", ModalSubmit, false),
    ] {
        assert_eq!(billing::route::requires_owned(route, kind), expected);
    }
    for (route, expected) in [
        ("result:broken", true),
        ("result", false),
        ("confirm:broken", false),
        ("new", false),
    ] {
        assert_eq!(
            S::parse(route).is_ok_and(|route| route.is_public()),
            expected
        );
    }
}
