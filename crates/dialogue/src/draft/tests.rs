use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Of(ChangeIntent);

impl Target for Of {
    fn intent(&self) -> ChangeIntent {
        self.0
    }
}

type W = Workspace<&'static str, Of, u32, String>;

fn key(value: &str) -> RequestKey {
    RequestKey::parse(value).unwrap()
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}

fn claim<'a>(d: &'a Draft<&'static str, Of>) -> GuardClaim<'a> {
    GuardClaim {
        draft: d.guard().draft().as_str(),
        revision: d.guard().revision().get(),
    }
}

fn ok_check(_: &Draft<&'static str, Of>) -> Result<(), &'static str> {
    Ok(())
}

fn preview(_: &Draft<&'static str, Of>) -> Result<u32, &'static str> {
    Ok(7)
}

fn prepare(w: &mut W, d: &Draft<&'static str, Of>, now: u64) -> Confirmation<Of, u32> {
    w.prepare(claim(d), at(now), ok_check, preview).unwrap()
}

/// 確定する。確定済みなら、そのときの受領を返す。
fn confirm(w: &mut W, c: &Confirmation<Of, u32>, now: u64) -> Result<String, ConfirmError> {
    let claim = GuardClaim {
        draft: c.guard().draft().as_str(),
        revision: c.guard().revision().get(),
    };
    match w.begin_confirm(c.id().as_str(), claim, at(now))? {
        Confirming::Done(r) => Ok(r),
        Confirming::Ready(ready) => {
            let r = format!("receipt-{now}");
            ready.commit(r.clone());
            Ok(r)
        }
    }
}

#[test]
fn 要求の鍵は空でない表示できるascii() {
    assert!(RequestKey::parse("abc-123_XYZ").is_some());
    assert!(RequestKey::parse("").is_none());
    assert!(RequestKey::parse("a b").is_none());
    assert!(RequestKey::parse("あ").is_none());
}

#[test]
fn 保存すると版が上がり_古い版では保存できない() {
    let mut w = W::default();
    let first = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    assert_eq!(first.guard(), &DraftGuard::first(key("a")));
    let second = w
        .save(&key("b"), Some(claim(&first)), "y", None, at(1))
        .unwrap();
    assert_eq!(second.guard().draft(), &key("a"));
    assert_eq!(second.guard().revision().get(), 2);
    assert_eq!(
        w.save(&key("c"), Some(claim(&first)), "z", None, at(2)),
        Err(SaveError::Unavailable)
    );
    assert_eq!(
        w.save(&key("d"), None, "z", None, at(2)),
        Err(SaveError::AlreadyExists)
    );
}

#[test]
fn 同じ送信は一度だけ保存し_内容が違えば拒む() {
    let mut w = W::default();
    let d = w.save(&key("s"), None, "x", None, at(0)).unwrap();
    // 期限が切れていても、同じ送信には一度目の下書きを返す。
    assert_eq!(w.save(&key("s"), None, "x", None, at(100_000_000)), Ok(d));
    assert_eq!(
        w.save(&key("s"), None, "other", None, at(1)),
        Err(SaveError::AlreadyAdopted)
    );
    // 対象が違っても拒む。
    assert_eq!(
        w.save(&key("s"), None, "x", Some(Of(ChangeIntent::Correct)), at(1)),
        Err(SaveError::AlreadyAdopted)
    );
}

#[test]
fn 下書きは24時間使え_時計が戻っても使える() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(1_000)).unwrap();
    assert!(d.is_live(at(1_000 + 86_399_999)));
    assert!(!d.is_live(at(1_000 + 86_400_000)));
    assert!(d.is_live(at(0)));
    assert!(w.current(at(1_000 + 86_400_000)).is_none());
    // 期限が切れたら、新しく始められる。
    assert!(w
        .save(&key("b"), None, "y", None, at(1_000 + 86_400_000))
        .is_ok());
}

#[test]
fn 確認は10分使え_同じ版なら出し直さない() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let c = prepare(&mut w, &d, 5);
    assert_eq!(c.id().as_str(), "a-1-5");
    assert_eq!(c.expires(), at(600_005));
    assert_eq!(prepare(&mut w, &d, 6), c);
    assert_eq!(w.active_confirmation(at(6)), Some(&c));
    // 期限が切れたら、別の名前で出し直す。
    let renewed = prepare(&mut w, &d, 600_005);
    assert_eq!(renewed.id().as_str(), "a-1-600005");
    assert_eq!(confirm(&mut w, &c, 600_006), Err(ConfirmError::Expired));
}

#[test]
fn 確認は規則を先に確かめ_出したままなら内容を作り直さない() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    assert_eq!(
        w.prepare(claim(&d), at(1), |_| Err("bad"), preview),
        Err(PrepareError::Content("bad"))
    );
    assert!(w.confirmations.is_empty());
    let c = prepare(&mut w, &d, 1);
    // 出したままの確認があれば、内容の計算が失敗するようになっていても、それを返す。
    assert_eq!(
        w.prepare(claim(&d), at(2), ok_check, |_| Err("members changed")),
        Ok(c)
    );
    // 規則の誤りは、出したままの確認より先に見る。
    assert_eq!(
        w.prepare(claim(&d), at(2), |_| Err("bad"), preview),
        Err(PrepareError::Content("bad"))
    );
}

#[test]
fn 確定すると受領が残り_二度目は同じ受領を返す() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let c = prepare(&mut w, &d, 1);
    let r = confirm(&mut w, &c, 2).unwrap();
    assert!(w.draft.is_none());
    // 下書きも確認も期限が切れたあとでも、同じ受領を返す。
    assert_eq!(confirm(&mut w, &c, 100_000_000), Ok(r));
    assert_eq!(w.receipts.len(), 1);
    // 別の版を名乗れば拒む。
    let other = GuardClaim {
        draft: "a",
        revision: 2,
    };
    assert!(matches!(
        w.begin_confirm(c.id().as_str(), other, at(3)),
        Err(ConfirmError::Mismatch)
    ));
}

#[test]
fn 確定の誤りの順() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let c = prepare(&mut w, &d, 1);
    let wrong = GuardClaim {
        draft: "a",
        revision: 9,
    };
    assert!(matches!(
        w.begin_confirm("missing", claim(&d), at(2)),
        Err(ConfirmError::NotFound)
    ));
    assert!(matches!(
        w.begin_confirm("", claim(&d), at(2)),
        Err(ConfirmError::NotFound)
    ));
    assert!(matches!(
        w.begin_confirm(c.id().as_str(), wrong, at(2)),
        Err(ConfirmError::Expired)
    ));
    // 下書きが新しい版になったら、古い版の確認は確定できない。
    w.save(&key("b"), Some(claim(&d)), "y", None, at(2))
        .unwrap();
    assert_eq!(confirm(&mut w, &c, 3), Err(ConfirmError::Unavailable));
}

#[test]
fn 確かめただけで捨てれば何も変わらず_失敗にすると確定できない() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let c = prepare(&mut w, &d, 1);
    let before = w.clone();
    let Ok(Confirming::Ready(ready)) = w.begin_confirm(c.id().as_str(), claim(&d), at(2)) else {
        panic!("確定できるはず");
    };
    drop(ready);
    assert_eq!(w, before);
    let Ok(Confirming::Ready(ready)) = w.begin_confirm(c.id().as_str(), claim(&d), at(2)) else {
        panic!("確定できるはず");
    };
    ready.fail();
    assert_eq!(w.confirmations[c.id()].status(), ConfirmationStatus::Failed);
    assert_eq!(confirm(&mut w, &c, 3), Err(ConfirmError::Expired));
    // 失敗した確認は使えないので、同じ版で出し直せる。
    assert_ne!(prepare(&mut w, &d, 4).id(), c.id());
}

#[test]
fn 取消は下書きなしで確定でき_下書きを消さない() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let cancel =
        Confirmation::cancellation(&key("req"), Of(ChangeIntent::Cancel), 3, at(1)).unwrap();
    assert_eq!(cancel.id().as_str(), "req");
    assert_eq!(cancel.guard(), &DraftGuard::first(key("req")));
    w.confirmations.insert(cancel.id().clone(), cancel.clone());
    assert!(confirm(&mut w, &cancel, 2).is_ok());
    assert_eq!(w.draft.as_ref(), Some(&d));
}

#[test]
fn 訂正は確定すると下書きを消す() {
    let mut w = W::default();
    let d = w
        .save(&key("a"), None, "x", Some(Of(ChangeIntent::Correct)), at(0))
        .unwrap();
    let c = prepare(&mut w, &d, 1);
    assert_eq!(c.target(), Some(&Of(ChangeIntent::Correct)));
    confirm(&mut w, &c, 2).unwrap();
    assert!(w.draft.is_none());
}

#[test]
fn 破棄と置き換えは一度だけ行い_その下書きの確認をすべて使えなくする() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let c = prepare(&mut w, &d, 1);
    w.discard(&key("r"), claim(&d), at(2)).unwrap();
    assert!(w.draft.is_none());
    assert_eq!(w.confirmations[c.id()].status(), ConfirmationStatus::Failed);
    assert_eq!(w.discard(&key("r"), claim(&d), at(3)), Ok(()));
    let other = GuardClaim {
        draft: "a",
        revision: 2,
    };
    assert_eq!(
        w.discard(&key("r"), other, at(3)),
        Err(DiscardError::Mismatch)
    );
    assert_eq!(
        w.discard(&key("r2"), claim(&d), at(3)),
        Err(DiscardError::Unavailable)
    );

    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let old = prepare(&mut w, &d, 1);
    let newer = w
        .replace(&key("r"), claim(&d), &key("b"), "y", None, at(2))
        .unwrap();
    assert_eq!(newer.guard(), &DraftGuard::first(key("b")));
    assert_eq!(w.draft.as_ref(), Some(&newer));
    assert_eq!(
        w.confirmations[old.id()].status(),
        ConfirmationStatus::Failed
    );
    // 同じ要求には、一度目の新しい下書きを返す。
    assert_eq!(
        w.replace(&key("r"), claim(&d), &key("c"), "z", None, at(3)),
        Ok(newer)
    );
    assert_eq!(
        w.replace(&key("r"), other, &key("c"), "z", None, at(3)),
        Err(ReplaceError::Mismatch)
    );
}

#[test]
fn 破棄_置き換え_確定はどの順でも勝つのは一つ() {
    for first in 0..3 {
        let mut w = W::default();
        let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
        let c = prepare(&mut w, &d, 1);
        let results = match first {
            0 => [
                w.discard(&key("d"), claim(&d), at(2)).is_ok(),
                w.replace(&key("r"), claim(&d), &key("b"), "y", None, at(3))
                    .is_ok(),
                confirm(&mut w, &c, 4).is_ok(),
            ],
            1 => [
                w.replace(&key("r"), claim(&d), &key("b"), "y", None, at(2))
                    .is_ok(),
                w.discard(&key("d"), claim(&d), at(3)).is_ok(),
                confirm(&mut w, &c, 4).is_ok(),
            ],
            _ => [
                confirm(&mut w, &c, 2).is_ok(),
                w.discard(&key("d"), claim(&d), at(3)).is_ok(),
                w.replace(&key("r"), claim(&d), &key("b"), "y", None, at(4))
                    .is_ok(),
            ],
        };
        assert_eq!(results.iter().filter(|ok| **ok).count(), 1, "{first}");
    }
}

#[test]
fn 版を使い切った下書きは保存できない() {
    let mut w = W::default();
    let last = DraftGuard::new(key("a"), Revision::new(u64::MAX).unwrap());
    w.draft = Some(Draft::restore(last, "x", None, at(0)));
    let claim = GuardClaim {
        draft: "a",
        revision: u64::MAX,
    };
    assert_eq!(
        w.save(&key("s"), Some(claim), "y", None, at(1)),
        Err(SaveError::Unavailable)
    );
}

#[test]
fn 置き換えの二度目は新しい入力を見ず_対象を持つ下書きにできる() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let newer = w
        .replace(
            &key("r"),
            claim(&d),
            &key("b"),
            "y",
            Some(Of(ChangeIntent::Correct)),
            at(1),
        )
        .unwrap();
    assert_eq!(newer.target(), Some(&Of(ChangeIntent::Correct)));
    assert_eq!(
        w.replace(&key("r"), claim(&d), &key("c"), "other", None, at(2)),
        Ok(newer)
    );
}

#[test]
fn 破棄で使えなくなるのは同じ下書きの確認だけ() {
    let mut w = W::default();
    let d1 = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let old = prepare(&mut w, &d1, 1);
    let d2 = w
        .save(&key("b"), Some(claim(&d1)), "y", None, at(2))
        .unwrap();
    let newer = prepare(&mut w, &d2, 3);
    let cancel = Confirmation::cancellation(&key("q"), Of(ChangeIntent::Cancel), 0, at(3)).unwrap();
    w.confirmations.insert(cancel.id().clone(), cancel.clone());
    w.discard(&key("d"), claim(&d2), at(4)).unwrap();
    assert_eq!(
        w.confirmations[old.id()].status(),
        ConfirmationStatus::Failed
    );
    assert_eq!(
        w.confirmations[newer.id()].status(),
        ConfirmationStatus::Failed
    );
    assert_eq!(
        w.confirmations[cancel.id()].status(),
        ConfirmationStatus::Pending
    );
}

#[test]
fn 今の確認は今の版の使える確認だけ() {
    let mut w = W::default();
    assert!(w.active_confirmation(at(0)).is_none());
    let d1 = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    let c1 = prepare(&mut w, &d1, 1);
    assert_eq!(w.active_confirmation(at(2)), Some(&c1));
    assert!(w.active_confirmation(at(600_001)).is_none());
    let d2 = w
        .save(&key("b"), Some(claim(&d1)), "y", None, at(2))
        .unwrap();
    assert!(w.active_confirmation(at(3)).is_none());
    let c2 = prepare(&mut w, &d2, 3);
    // 時計が戻っても、使えるまま。
    assert_eq!(w.active_confirmation(at(0)), Some(&c2));
}

#[test]
fn 取消は期限を過ぎると確定できず_訂正は下書きの期限切れで確定できない() {
    let mut w = W::default();
    let cancel = Confirmation::cancellation(&key("q"), Of(ChangeIntent::Cancel), 0, at(0)).unwrap();
    w.confirmations.insert(cancel.id().clone(), cancel.clone());
    assert_eq!(
        confirm(&mut w, &cancel, 600_000),
        Err(ConfirmError::Expired)
    );

    let mut w = W::default();
    let d = w
        .save(&key("a"), None, "x", Some(Of(ChangeIntent::Correct)), at(0))
        .unwrap();
    let c = prepare(&mut w, &d, 86_399_999);
    assert_eq!(
        confirm(&mut w, &c, 86_400_000),
        Err(ConfirmError::Unavailable)
    );
}

#[test]
fn 内容が作れなければ確認を出さない() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    assert_eq!(
        w.prepare(claim(&d), at(1), ok_check, |_| Err("calc")),
        Err(PrepareError::Content("calc"))
    );
    assert!(w.confirmations.is_empty());
}

#[test]
fn 期限が表せない時刻では確認を出さない() {
    let end = Timestamp::from_signed_unix_millis(i64::MAX);
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, end).unwrap();
    assert_eq!(
        w.prepare(claim(&d), end, ok_check, preview),
        Err(PrepareError::Unavailable)
    );
    assert!(Confirmation::cancellation(&key("q"), Of(ChangeIntent::Cancel), 0, end).is_none());
}

#[test]
fn 同じ送信の二度目は_下書きの有無や版より先に見る() {
    let mut w = W::default();
    let d = w.save(&key("s"), None, "x", None, at(0)).unwrap();
    // 使える下書きがあっても、同じ送信なら一度目を返す（AlreadyExists にしない）。
    assert_eq!(w.save(&key("s"), None, "x", None, at(1)), Ok(d.clone()));
    let stale = GuardClaim {
        draft: "zzz",
        revision: 0,
    };
    assert_eq!(w.save(&key("s"), Some(stale), "x", None, at(1)), Ok(d));
}

#[test]
fn 版0や形の崩れた版はどれも指さない() {
    let mut w = W::default();
    let d = w.save(&key("a"), None, "x", None, at(0)).unwrap();
    for (draft, revision) in [("a", 0), ("", 1), ("a ", 1), ("A", 1)] {
        let claim = GuardClaim { draft, revision };
        assert!(!claim.refers_to(d.guard()));
        assert_eq!(
            w.prepare(claim, at(1), ok_check, preview),
            Err(PrepareError::Unavailable)
        );
    }
}
