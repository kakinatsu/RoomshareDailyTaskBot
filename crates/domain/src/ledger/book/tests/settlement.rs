use super::*;
use crate::{SettlementDetails, SettlementPlan, SettlementTransfer};
use std::num::NonZeroU32;

fn settlement_id(n: u64) -> SettlementId {
    SettlementId::parse(&format!("S-{n}")).unwrap()
}

fn add_expense(state: &mut BookState, terms: ExpenseTerms) {
    state
        .append(
            meta(EventSeq::after(state.last_sequence()).unwrap().get()),
            EventKind::ExpenseRegistered { terms },
        )
        .unwrap();
}

pub(super) fn close(state: &mut BookState, n: u64) {
    let plan = state.plan_settlement().unwrap();
    state
        .confirm_settlement(
            meta(EventSeq::after(state.last_sequence()).unwrap().get()),
            settlement_id(n),
            &plan,
        )
        .unwrap();
}

fn transfer(sender: u64, receiver: u64, amount: i64) -> SettlementTransfer {
    SettlementTransfer::new(member(sender), member(receiver), yen(amount)).unwrap()
}

fn ready(state: &BookState) -> SettlementDetails {
    let SettlementPlan::Ready(details) = state.plan_settlement().unwrap() else {
        panic!("expected business events to close");
    };
    details
}

fn historical_close(
    mut details: SettlementDetails,
    transfers: Vec<SettlementTransfer>,
    carry: Amounts,
    delta: Amounts,
) -> RecordedEvent {
    details.calculation_rule_version = NonZeroU32::new(7).unwrap();
    details.transfers = transfers;
    details.carry = carry.into_iter().collect();
    RecordedEvent {
        meta: meta(details.through.get() + 1),
        kind: EventKind::SettlementConfirmed {
            id: settlement_id(1),
            details: Box::new(details),
        },
        delta: delta.into_iter().collect(),
    }
}

fn recorded_details(event: &mut RecordedEvent) -> &mut SettlementDetails {
    let EventKind::SettlementConfirmed { details, .. } = &mut event.kind else {
        panic!("expected closing event");
    };
    details
}

#[test]
fn matching_reorders_remaining_amounts_and_breaks_ties_by_string_id() {
    let (transfers, _) = calculate(&BTreeMap::from([
        (member(1), q(-8, 1)),
        (member(2), q(-5, 1)),
        (member(3), q(6, 1)),
        (member(4), q(4, 1)),
        (member(5), q(3, 1)),
    ]))
    .unwrap();
    assert_eq!(
        transfers,
        vec![
            transfer(1, 3, 6),
            transfer(2, 4, 4),
            transfer(1, 5, 2),
            transfer(2, 5, 1)
        ]
    );

    let (transfers, _) = calculate(&BTreeMap::from([
        (member(1), q(-1, 1)),
        (member(2), q(1, 2)),
        (member(10), q(1, 2)),
    ]))
    .unwrap();
    assert_eq!(transfers, vec![transfer(1, 10, 1)]);
    let (transfers, _) = calculate(&BTreeMap::from([
        (member(1), q(2, 1)),
        (member(2), q(-1, 1)),
        (member(10), q(-1, 1)),
    ]))
    .unwrap();
    assert_eq!(transfers, vec![transfer(10, 1, 1), transfer(2, 1, 1)]);
}

#[test]
fn zero_delta_correction_invalidates_the_plan_without_changing_balances() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1200));
    let before = state.clone();
    let plan = state.plan_settlement().unwrap();
    assert_eq!(state, before);

    state
        .append(meta(2), correction(1, 1, equal_two(1200)))
        .unwrap();
    assert_eq!(state.balances(), before.balances());
    let after = state.clone();
    assert_eq!(
        state.confirm_settlement(meta(3), settlement_id(1), &plan),
        Err(AccountingError::StaleSettlementPlan)
    );
    assert_eq!(state, after);

    close(&mut state, 1);
    let receipt = state.settlement(&settlement_id(1)).unwrap();
    assert_eq!(receipt.details.through, EventSeq::new(2).unwrap());
    assert_eq!(receipt.details.target_count, 2);
    assert_eq!(receipt.details.targets[1].record_id, record(2));
    assert_eq!(receipt.details.transfers, vec![transfer(2, 1, 600)]);
}

#[test]
fn checkpoint_resume_matches_full_replay_with_prior_references() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1201));
    close(&mut state, 1);
    let base = state.clone();
    let checkpoint = base.latest_checkpoint().unwrap();
    assert_eq!(checkpoint.through, EventSeq::new(2).unwrap());
    assert_eq!(
        checkpoint.balances,
        Vec::from_iter(two_party(q(1, 2), q(-1, 2)))
    );

    add_expense(&mut state, equal_two(200));
    assert_eq!(
        state.balances(),
        &three_party(q(201, 2), q(-201, 2), q(0, 1))
    );
    let after_expense = base
        .clone()
        .resume_from_checkpoint(
            &checkpoint,
            state.events()[2..].iter().map(RecordedEvent::from),
        )
        .unwrap();
    assert_eq!(after_expense, state);

    state
        .append(meta(4), correction(1, 1, equal_two(1001)))
        .unwrap();
    state
        .append(
            meta(5),
            adjustment(
                member(1),
                member(2),
                1,
                Some(AdjustmentReference::Settlement(settlement_id(1))),
            ),
        )
        .unwrap();
    close(&mut state, 2);
    let resumed = base
        .resume_from_checkpoint(
            &checkpoint,
            state.events()[2..].iter().map(RecordedEvent::from),
        )
        .unwrap();
    let replayed = BookState::audit(
        book(),
        members(),
        state.events().iter().map(RecordedEvent::from),
        [checkpoint, state.latest_checkpoint().unwrap()],
    )
    .unwrap();
    assert_eq!(resumed, replayed);
    assert_eq!(resumed, state);
    assert_eq!(
        resumed.assigned_settlement(&record(1)),
        Some(&settlement_id(1))
    );
    assert_eq!(
        resumed.assigned_settlement(&record(4)),
        Some(&settlement_id(2))
    );
}

#[test]
fn zero_transfers_still_close_business_events() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1));
    close(&mut state, 1);
    let receipt = state.settlement(&settlement_id(1)).unwrap();
    assert!(receipt.details.transfers.is_empty());
    assert_eq!(
        state.assigned_settlement(&record(1)),
        Some(&settlement_id(1))
    );
    let plan = state.plan_settlement().unwrap();
    assert_eq!(
        plan,
        SettlementPlan::CarryOnly(two_party(q(1, 2), q(-1, 2)))
    );
    assert_eq!(
        state.confirm_settlement(meta(3), settlement_id(2), &plan),
        Err(AccountingError::NoSettlementTargets)
    );

    let mut two_yen = BookState::new(book(), members()).unwrap();
    add_expense(&mut two_yen, equal_two(2));
    assert_eq!(ready(&two_yen).transfers, vec![transfer(2, 1, 1)]);
    assert!(ready(&two_yen).carry.is_empty());
}

#[test]
fn carry_combines_with_the_next_expense_without_reassigning_prior_targets() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1201));
    close(&mut state, 1);
    let first = state.events()[1].clone();
    let receipt = first.settlement().unwrap();
    assert_eq!(receipt.details.transfers, vec![transfer(2, 1, 600)]);
    assert_eq!(
        receipt.details.carry,
        Vec::from_iter(two_party(q(1, 2), q(-1, 2)))
    );

    add_expense(&mut state, terms(3, member(2), vec![member(1), member(2)]));
    close(&mut state, 2);
    let receipt = state.settlement(&settlement_id(2)).unwrap();
    assert_eq!(receipt.details.transfers, vec![transfer(1, 2, 1)]);
    assert!(receipt.details.carry.is_empty());
    assert_eq!(receipt.details.target_count, 1);
    assert_eq!(receipt.details.targets[0].record_id, record(3));
    assert_eq!(state.events()[1], first);
}

#[test]
fn preview_and_close_assign_all_events_once_with_the_expected_delta() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1200));
    add_expense(&mut state, equal_two(200));
    let before = state.clone();
    assert_eq!(ready(&state).transfers, vec![transfer(2, 1, 700)]);
    assert_eq!(state, before);
    close(&mut state, 1);
    let receipt = state.settlement(&settlement_id(1)).unwrap();
    assert_eq!(receipt.delta.amounts(), &two_party(q(-700, 1), q(700, 1)));
    assert_eq!(receipt.details.target_count, 2);
    assert!(receipt.details.carry.is_empty());
    for target in [record(1), record(2)] {
        assert_eq!(state.assigned_settlement(&target), Some(&settlement_id(1)));
    }
    assert_eq!(state.assigned_settlement(&record(3)), None);
    assert_eq!(
        state.plan_settlement(),
        Ok(SettlementPlan::CarryOnly(Amounts::new()))
    );
}

#[test]
fn closed_expense_corrections_settle_only_the_increment_and_keep_the_original() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1200));
    close(&mut state, 1);
    let original = state.events().to_vec();
    for (id, previous, amount, expected) in [
        (2, 1, 1000, transfer(1, 2, 100)),
        (3, 3, 1400, transfer(2, 1, 200)),
    ] {
        let sequence = EventSeq::after(state.last_sequence()).unwrap().get();
        state
            .append(meta(sequence), correction(1, previous, equal_two(amount)))
            .unwrap();
        close(&mut state, id);
        let receipt = state.settlement(&settlement_id(id)).unwrap();
        assert_eq!(receipt.details.transfers, vec![expected]);
        assert_eq!(receipt.details.target_count, 1);
        assert_eq!(receipt.details.targets[0].record_id, record(sequence));
        assert_eq!(
            state.assigned_settlement(&record(sequence)),
            Some(&settlement_id(id))
        );
    }
    assert_eq!(
        state.assigned_settlement(&record(1)),
        Some(&settlement_id(1))
    );
    assert_eq!(&state.events()[..2], &original);

    let mut backdated = meta(7);
    backdated.occurred_at = Timestamp::from_signed_unix_millis(0);
    state
        .append(
            backdated,
            EventKind::ExpenseRegistered {
                terms: equal_two(2),
            },
        )
        .unwrap();
    assert_eq!(ready(&state).targets[0].record_id, record(7));
}

#[test]
fn correcting_a_closed_3000_yen_expense_to_2800_uses_only_the_refund() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(3000));
    close(&mut state, 1);
    let original = state.events().to_vec();
    state
        .append(meta(3), correction(1, 1, equal_two(2800)))
        .unwrap();
    assert_eq!(
        state.events()[2].delta().amounts(),
        &two_party(q(-100, 1), q(100, 1))
    );
    close(&mut state, 2);
    let receipt = state.settlement(&settlement_id(2)).unwrap();
    assert_eq!(receipt.details.transfers, vec![transfer(1, 2, 100)]);
    assert_eq!(receipt.details.targets[0].record_id, record(3));
    assert_eq!(receipt.details.target_count, 1);
    assert_eq!(&state.events()[..2], &original);
}

#[test]
fn replay_resolves_settlement_references_only_against_its_prior_book_history() {
    let mut first = BookState::new(book(), members()).unwrap();
    add_expense(&mut first, equal_two(1200));
    let before_close = first.clone();
    close(&mut first, 1);
    let kind = adjustment(
        member(1),
        member(2),
        10,
        Some(AdjustmentReference::Settlement(settlement_id(1))),
    );
    first.append(meta(3), kind).unwrap();
    let event = RecordedEvent::from(&first.events()[2]);
    let mut wrong_kind = event.clone();
    let EventKind::BalanceAdjusted { reference, .. } = &mut wrong_kind.kind else {
        panic!("expected an adjustment");
    };
    *reference = Some(AdjustmentReference::Record(record(2)));
    let mut closed = before_close.clone();
    closed
        .apply(RecordedEvent::from(&first.events()[1]))
        .unwrap();
    let before = closed.clone();
    assert_eq!(
        closed.append(wrong_kind.meta.clone(), wrong_kind.kind.clone()),
        Err(AccountingError::WrongRecordKind)
    );
    assert_eq!(
        closed.apply(wrong_kind),
        Err(AccountingError::WrongRecordKind)
    );
    assert_eq!(closed, before);
    closed.apply(event.clone()).unwrap();
    assert_eq!(closed, first);

    let mut future_ref = event.clone();
    future_ref.meta = meta(2);
    let mut prefix = before_close.clone();
    assert_eq!(
        prefix.apply(future_ref),
        Err(AccountingError::UnknownSettlement)
    );
    assert_eq!(prefix, before_close);

    let other_book = BookId::parse("guild-2").unwrap();
    let mut other = BookState::new(other_book.clone(), members()).unwrap();
    for sequence in 1..=2 {
        let mut meta = meta(sequence);
        meta.book_id = other_book.clone();
        other
            .append(
                meta,
                EventKind::ExpenseRegistered {
                    terms: equal_two(1),
                },
            )
            .unwrap();
    }
    let before = other.clone();
    assert_eq!(other.apply(event.clone()), Err(AccountingError::WrongBook));
    let mut foreign_ref = event;
    foreign_ref.meta.book_id = other_book;
    assert_eq!(
        other.apply(foreign_ref),
        Err(AccountingError::UnknownSettlement)
    );
    assert_eq!(other, before);
}

#[test]
fn historic_tie_preserves_the_saved_recipient_and_carry() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1));
    add_expense(&mut state, terms(1, member(3), vec![member(2), member(3)]));
    let details = ready(&state);
    assert_eq!(details.transfers, vec![transfer(2, 1, 1)]);
    let carry = three_party(q(1, 2), q(0, 1), q(-1, 2));
    let old = historical_close(
        details,
        vec![transfer(2, 3, 1)],
        carry.clone(),
        BTreeMap::from([(member(2), q(1, 1)), (member(3), q(-1, 1))]),
    );
    let before = state.clone();
    assert_eq!(
        state.append(old.meta.clone(), old.kind.clone()),
        Err(AccountingError::StaleSettlementPlan)
    );
    assert_eq!(state, before);
    state.apply(old).unwrap();
    let replayed = BookState::audit(
        book(),
        members(),
        state.events().iter().map(RecordedEvent::from),
        [state.latest_checkpoint().unwrap()],
    )
    .unwrap();
    let receipt = replayed.settlement(&settlement_id(1)).unwrap();
    assert_eq!(receipt.details.transfers, vec![transfer(2, 3, 1)]);
    assert_eq!(receipt.details.calculation_rule_version.get(), 7);
    assert_eq!(replayed.balances(), &carry);
}

#[test]
fn historic_carry_alone_cannot_start_a_new_settlement() {
    let mut state = BookState::new(book(), members()).unwrap();
    let allocation =
        AllocationSpec::ratio(vec![(member(1), q(3, 1)), (member(2), q(1, 1))]).unwrap();
    add_expense(
        &mut state,
        ExpenseTerms::new(yen(1), member(1), allocation).unwrap(),
    );
    let carry = two_party(q(-3, 4), q(3, 4));
    let old = historical_close(
        ready(&state),
        vec![transfer(2, 1, 1)],
        carry.clone(),
        two_party(q(-1, 1), q(1, 1)),
    );
    state.apply(old).unwrap();
    let plan = state.plan_settlement().unwrap();
    assert_eq!(plan, SettlementPlan::CarryOnly(carry));
    let before = state.clone();
    assert_eq!(
        state.confirm_settlement(meta(3), settlement_id(2), &plan),
        Err(AccountingError::NoSettlementTargets)
    );
    assert_eq!(state, before);
}

#[test]
fn replay_rejects_invalid_closings_without_mutating_projections() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1201));
    close(&mut state, 1);
    add_expense(&mut state, equal_two(200));
    add_expense(&mut state, equal_two(2));
    let prefix = state.clone();
    close(&mut state, 2);
    let event = RecordedEvent::from(&state.events()[4]);
    type InvalidEvent = (fn(&mut RecordedEvent), AccountingError);
    let mutations: &[InvalidEvent] = &[
        (
            |e| {
                let EventKind::SettlementConfirmed { id, .. } = &mut e.kind else {
                    panic!("expected closing event");
                };
                *id = settlement_id(1);
            },
            AccountingError::DuplicateSettlement,
        ),
        (
            |e| {
                // The net adjustment is unchanged, but M-3 both receives and pays.
                recorded_details(e).transfers = vec![transfer(2, 3, 101), transfer(3, 1, 101)];
            },
            AccountingError::InvalidSettlementTransfer,
        ),
        (
            |e| {
                recorded_details(e).target_count += 1;
            },
            AccountingError::InvalidSettlementTargets,
        ),
        (
            |e| {
                recorded_details(e).targets.pop();
            },
            AccountingError::InvalidSettlementTargets,
        ),
        (
            |e| {
                let targets = &mut recorded_details(e).targets;
                targets[1] = targets[0].clone();
            },
            AccountingError::InvalidSettlementTargets,
        ),
        (
            |e| {
                recorded_details(e).targets[0].record_id = record(1);
            },
            AccountingError::InvalidSettlementTargets,
        ),
        (
            |e| {
                recorded_details(e).targets[0].record_id = record(2);
            },
            AccountingError::InvalidSettlementTargets,
        ),
        (
            |e| {
                recorded_details(e).targets[0].record_id = record(6);
            },
            AccountingError::InvalidSettlementTargets,
        ),
        (
            |e| {
                recorded_details(e).targets[0].book_id = BookId::parse("guild-2").unwrap();
            },
            AccountingError::WrongBook,
        ),
        (
            |e| {
                recorded_details(e).previous = None;
            },
            AccountingError::InvalidSettlementRange,
        ),
        (
            |e| {
                recorded_details(e).through =
                    EventSeq::new(recorded_details(e).through.get() - 1).unwrap();
            },
            AccountingError::InvalidSettlementRange,
        ),
        (
            |e| {
                e.delta = two_party(q(101, 1), q(-101, 1)).into_iter().collect();
            },
            AccountingError::SavedDeltaMismatch,
        ),
        (
            |e| {
                e.delta = two_party(q(-100, 1), q(100, 1)).into_iter().collect();
            },
            AccountingError::SavedDeltaMismatch,
        ),
        (
            |e| {
                recorded_details(e).carry.clear();
            },
            AccountingError::InvalidSettlementBalances,
        ),
        (
            |e| {
                recorded_details(e).carry.push((member(4), q(0, 1)));
            },
            AccountingError::UnknownMember,
        ),
    ];
    for &(corrupt, error) in mutations {
        let mut replaying = prefix.clone();
        let mut bad = event.clone();
        corrupt(&mut bad);
        assert_eq!(replaying.apply(bad), Err(error));
        assert_eq!(replaying, prefix);
        replaying.apply(event.clone()).unwrap();
        assert_eq!(replaying, state);
    }
}

#[test]
fn audit_rejects_checkpoint_corruption_and_locally_consistent_history_tampering() {
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(1201));
    close(&mut state, 1);
    let checkpoint = state.latest_checkpoint().unwrap();
    let changed_balance = Vec::from_iter(two_party(q(3, 4), q(-3, 4)));
    let records = || state.events().iter().map(RecordedEvent::from);
    for bad in [
        SettlementCheckpoint {
            through: EventSeq::FIRST,
            ..checkpoint.clone()
        },
        SettlementCheckpoint {
            settlement_id: settlement_id(2),
            ..checkpoint.clone()
        },
        SettlementCheckpoint {
            balances: changed_balance.clone(),
            ..checkpoint.clone()
        },
    ] {
        assert_eq!(
            state.clone().resume_from_checkpoint(&bad, []),
            Err(AccountingError::InvalidCheckpoint)
        );
        assert_eq!(
            BookState::audit(book(), members(), records(), [bad]),
            Err(AccountingError::InvalidCheckpoint)
        );
    }
    assert_eq!(
        BookState::audit(book(), members(), records(), []),
        Err(AccountingError::InvalidCheckpoint)
    );
    let mut events: Vec<_> = records().collect();
    let details = recorded_details(&mut events[1]);
    details.before = Vec::from_iter(two_party(q(2403, 4), q(-2403, 4)));
    details.carry = changed_balance.clone();
    let bad = SettlementCheckpoint {
        balances: changed_balance,
        ..checkpoint
    };
    assert_eq!(
        BookState::audit(book(), members(), events, [bad]),
        Err(AccountingError::InvalidSettlementBalances)
    );
}

#[test]
fn internally_computed_transfers_can_exceed_the_input_digit_limit() {
    let mut state = BookState::new(book(), members()).unwrap();
    let amount = PositiveYen::parse_input(&"9".repeat(100)).unwrap();
    let expected = BigInt::from(2) * (BigInt::from(10).pow(100) - 1);
    for _ in 0..2 {
        add_expense(
            &mut state,
            ExpenseTerms::new(
                amount.clone(),
                member(1),
                AllocationSpec::equal(vec![member(2)]).unwrap(),
            )
            .unwrap(),
        );
    }
    close(&mut state, 1);
    let replayed = BookState::replay(
        book(),
        members(),
        state.events().iter().map(RecordedEvent::from),
    )
    .unwrap();
    let receipt = replayed.settlement(&settlement_id(1)).unwrap();
    assert_eq!(
        receipt.details.transfers[0].amount().as_integer(),
        &expected
    );
    assert_eq!(replayed, state);
}

#[test]
fn replay_rejects_a_closing_that_carries_a_whole_yen_or_more() {
    // 送金なしで、残高 ±50 円をそのまま繰り越す精算。前後の残高はつり合うが、
    // 繰越は 1 円未満の端数だけと決まっているので拒む（check_carry の役目）。
    let mut state = BookState::new(book(), members()).unwrap();
    add_expense(&mut state, equal_two(100));
    let carry = two_party(q(50, 1), q(-50, 1));
    let old = historical_close(ready(&state), vec![], carry, BTreeMap::new());
    let before = state.clone();
    assert_eq!(
        state.apply(old),
        Err(AccountingError::InvalidSettlementBalances)
    );
    assert_eq!(state, before);
    // 1 円未満なら繰り越せる（同じ形で、端数だけを残す精算）。
    let mut state = BookState::new(book(), members()).unwrap();
    let allocation =
        AllocationSpec::ratio(vec![(member(1), q(3, 1)), (member(2), q(1, 1))]).unwrap();
    add_expense(
        &mut state,
        ExpenseTerms::new(yen(1), member(1), allocation).unwrap(),
    );
    let old = historical_close(
        ready(&state),
        vec![],
        two_party(q(1, 4), q(-1, 4)),
        BTreeMap::new(),
    );
    assert!(state.apply(old).is_ok());
}
