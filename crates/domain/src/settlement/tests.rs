use super::*;

fn user(n: &str) -> DiscordUserId {
    DiscordUserId::parse(n).unwrap()
}

fn at(ms: i64) -> Timestamp {
    Timestamp::from_signed_unix_millis(ms)
}

fn m(n: u64) -> MemberId {
    MemberId::parse(&format!("M-{n}")).unwrap()
}

fn amount(n: i64, d: i64) -> ExactAmount {
    ExactAmount::new(n.into(), d.into()).unwrap()
}

fn confirmation(status: SettlementStatus) -> SettlementConfirmation {
    SettlementConfirmation::restore(user("100"), status, at(1_000))
}

const OK: PlanCheck = PlanCheck {
    current: true,
    has_targets: true,
};

#[test]
fn 画面を開けるのは出した本人が期限内のときだけ() {
    let c = confirmation(SettlementStatus::Pending);
    assert_eq!(c.owner(), user("100"));
    assert!(c.is_open_for(user("100"), at(999)));
    assert!(!c.is_open_for(user("200"), at(999)), "別の人");
    assert!(
        !c.is_open_for(user("100"), at(1_000)),
        "期限ちょうどは切れている"
    );
    assert!(!c.is_open_for(user("100"), at(5_000)));
}

#[test]
fn 取りやめと確定済みは期限内でも開けない() {
    for status in [SettlementStatus::Discarded, SettlementStatus::Committed] {
        let c = confirmation(status);
        assert_eq!(c.status(), status);
        assert!(!c.is_open_for(user("100"), at(0)));
        assert_eq!(
            c.open(at(0)).unwrap_err(),
            SettlementConfirmError::Unavailable
        );
    }
}

#[test]
fn 期限切れは内容を確かめる前に断る() {
    let c = confirmation(SettlementStatus::Pending);
    assert_eq!(
        c.open(at(1_000)).unwrap_err(),
        SettlementConfirmError::Unavailable
    );
}

#[test]
fn 確定できるのは今の台帳と同じで対象があるとき() {
    let c = confirmation(SettlementStatus::Pending);
    assert_eq!(c.open(at(999)).unwrap().confirm(OK), Ok(()));
}

#[test]
fn 台帳が変わったことを対象がないことより先に言う() {
    let c = confirmation(SettlementStatus::Pending);
    let stale = |has_targets| PlanCheck {
        current: false,
        has_targets,
    };
    assert_eq!(
        c.open(at(0)).unwrap().confirm(stale(true)),
        Err(SettlementConfirmError::Stale)
    );
    assert_eq!(
        c.open(at(0)).unwrap().confirm(stale(false)),
        Err(SettlementConfirmError::Stale)
    );
    assert_eq!(
        c.open(at(0)).unwrap().confirm(PlanCheck {
            current: true,
            has_targets: false,
        }),
        Err(SettlementConfirmError::Empty)
    );
}

#[test]
fn 残高は繰越にそのあとの増減を足したもの() {
    let carry = [(m(1), amount(1, 4)), (m(2), amount(-1, 4))];
    let deltas = [
        (m(1), amount(100, 1)),
        (m(3), amount(-60, 1)),
        (m(1), amount(-40, 1)),
    ];
    let got = balances_after(carry, deltas);
    assert_eq!(
        got.into_iter().collect::<Vec<_>>(),
        vec![
            (m(1), amount(241, 4)),
            (m(2), amount(-1, 4)),
            (m(3), amount(-60, 1)),
        ]
    );
}

#[test]
fn 足して0になった人も残し_出てこない人は入れない() {
    let got = balances_after([(m(1), amount(10, 1))], [(m(1), amount(-10, 1))]);
    assert_eq!(got.len(), 1);
    assert!(got[&m(1)].is_zero());
    assert!(balances_after([], []).is_empty());
}

#[test]
fn 繰越に同じ人が二度あれば後の行を使う() {
    let got = balances_after([(m(1), amount(1, 1)), (m(1), amount(5, 1))], []);
    assert_eq!(got[&m(1)], amount(5, 1));
}
