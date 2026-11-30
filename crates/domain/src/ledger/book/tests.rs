use super::*;
use crate::AllocationSpec;
use num_bigint::BigInt;
use proptest::prelude::*;

mod settlement;

fn member(n: u64) -> MemberId {
    MemberId::parse(&format!("M-{n}")).unwrap()
}

fn record(n: u64) -> RecordId {
    RecordId::parse(&format!("E-{n}")).unwrap()
}

fn book() -> BookId {
    BookId::parse("guild-1").unwrap()
}

fn members() -> Vec<MemberId> {
    vec![member(1), member(2), member(3)]
}

fn meta(sequence: u64) -> EventMeta {
    EventMeta {
        book_id: book(),
        sequence: EventSeq::new(sequence).unwrap(),
        record_id: record(sequence),
        operation_id: OperationId::parse(&format!("op-{sequence}")).unwrap(),
        actor: Actor::Member(crate::member::DiscordUserId::parse("123").unwrap()),
        recorded_at: Timestamp::from_signed_unix_millis(10),
        occurred_at: Timestamp::from_signed_unix_millis(1),
    }
}

#[test]
fn 検証後の台帳にも記録時刻と発生時刻をミリ秒のまま保つ() {
    for (recorded, occurred) in [(1_795_161_600_123, 1_795_161_599_456), (0, -1_234)] {
        let mut state = BookState::new(book(), members()).unwrap();
        let meta = EventMeta {
            recorded_at: Timestamp::from_signed_unix_millis(recorded),
            occurred_at: Timestamp::from_signed_unix_millis(occurred),
            ..meta(1)
        };
        state
            .append(
                meta.clone(),
                EventKind::ExpenseRegistered {
                    terms: equal_two(9),
                },
            )
            .unwrap();
        assert_eq!(state.events()[0].meta(), &meta);
    }
}

fn reason() -> Reason {
    Reason::new(
        Some(crate::change::ReasonPreset::Other),
        "試験の理由".into(),
    )
    .unwrap()
}

fn yen(amount: i64) -> PositiveYen {
    PositiveYen::new(amount.into()).unwrap()
}

fn q(numerator: i64, denominator: i64) -> ExactAmount {
    ExactAmount::new(numerator.into(), denominator.into()).unwrap()
}

fn terms(amount: i64, payer: MemberId, participants: Vec<MemberId>) -> ExpenseTerms {
    ExpenseTerms::new(
        yen(amount),
        payer,
        AllocationSpec::equal(participants).unwrap(),
    )
    .unwrap()
}

fn equal_two(amount: i64) -> ExpenseTerms {
    terms(amount, member(1), vec![member(1), member(2)])
}

fn correction(original: u64, previous: u64, terms: ExpenseTerms) -> EventKind {
    EventKind::ExpenseCorrected {
        original: record(original),
        previous: record(previous),
        terms,
        reason: reason(),
    }
}

fn cancellation(original: u64, previous: u64) -> EventKind {
    EventKind::ExpenseCancelled {
        original: record(original),
        previous: record(previous),
        reason: reason(),
    }
}

fn adjustment(
    increase: MemberId,
    decrease: MemberId,
    amount: i64,
    reference: Option<AdjustmentReference>,
) -> EventKind {
    EventKind::BalanceAdjusted {
        adjustment: ManualBalanceAdjustment::new(increase, decrease, yen(amount)).unwrap(),
        reference,
        reason: reason(),
    }
}

fn cancel_adjustment(sequence: u64) -> EventKind {
    EventKind::AdjustmentCancelled {
        adjustment: record(sequence),
        reason: reason(),
    }
}

fn two_party(a: ExactAmount, b: ExactAmount) -> Amounts {
    BTreeMap::from([(member(1), a), (member(2), b)])
}

fn three_party(a: ExactAmount, b: ExactAmount, c: ExactAmount) -> Amounts {
    let mut amounts = two_party(a, b);
    amounts.insert(member(3), c);
    amounts
}

#[test]
fn input_limits_are_distinct_from_exact_amounts_and_aggregates() {
    for input in ["", "0", "-1", "1.5", "１２", &"1".repeat(101)] {
        assert!(PositiveYen::parse_input(input).is_err(), "{input}");
    }
    for input in [
        "0.0",
        "1.",
        ".1",
        "1.2.3",
        "-1",
        &format!("1.{}1", "0".repeat(99)),
    ] {
        assert!(ExactAmount::parse_ratio_input(input).is_err(), "{input}");
    }
    let denominator = BigInt::from(10).pow(99);
    let ratio = ExactAmount::parse_ratio_input(&format!("1.{}1", "0".repeat(98))).unwrap();
    assert_eq!(
        ratio.as_rational(),
        &BigRational::new(&denominator + 1, denominator)
    );
    assert!(MemberId::parse("123").is_err());
    assert!(RecordId::parse("M-1").is_err());
    assert!(BookId::parse("").is_err());
    assert!(OperationId::parse("op 1").is_err());

    let mut state = BookState::new(book(), members()).unwrap();
    let expense = ExpenseTerms::new(
        PositiveYen::parse_input(&"9".repeat(100)).unwrap(),
        member(1),
        AllocationSpec::equal(vec![member(1), member(2)]).unwrap(),
    )
    .unwrap();
    for sequence in 1..=3 {
        state
            .append(
                meta(sequence),
                EventKind::ExpenseRegistered {
                    terms: expense.clone(),
                },
            )
            .unwrap();
    }
    let expected = BigRational::new(BigInt::from(3) * (BigInt::from(10).pow(100) - 1), 2.into());
    assert_eq!(state.balances()[&member(1)].as_rational(), &expected);
    assert_eq!(state.balances()[&member(2)].as_rational(), &-expected);
}

#[test]
fn 分数は作るときに約分され_ゼロの分母は1になる() {
    for (n, d, expected) in [(4, 6, q(2, 3)), (0, 2, q(0, 1))] {
        assert_eq!(ExactAmount::new(n.into(), d.into()), Ok(expected));
    }
}

#[test]
fn adjustment_references_keep_record_and_settlement_ids_distinct() {
    let expense = record(1);
    let settlement = SettlementId::parse("S-1").unwrap();
    assert_eq!(
        RecordId::parse(settlement.as_str()),
        Err(AccountingError::InvalidId)
    );
    assert_eq!(
        SettlementId::parse(expense.as_str()),
        Err(AccountingError::InvalidId)
    );
    assert_eq!(SettlementId::parse("S-"), Err(AccountingError::InvalidId));

    let mut state = BookState::new(book(), members()).unwrap();
    let related_record = adjustment(
        member(1),
        member(2),
        100,
        Some(AdjustmentReference::Record(expense)),
    );
    assert_eq!(
        state.append(meta(1), related_record.clone()),
        Err(AccountingError::UnknownRecord)
    );
    state
        .append(
            meta(1),
            EventKind::ExpenseRegistered {
                terms: equal_two(1000),
            },
        )
        .unwrap();
    state.append(meta(2), related_record.clone()).unwrap();
    let related_settlement = adjustment(
        member(1),
        member(2),
        100,
        Some(AdjustmentReference::Settlement(settlement.clone())),
    );
    let before = state.clone();
    assert_eq!(
        state.append(meta(3), related_settlement.clone()),
        Err(AccountingError::UnknownSettlement)
    );
    assert_eq!(state, before);
    let plan = state.plan_settlement().unwrap();
    state
        .confirm_settlement(meta(3), settlement, &plan)
        .unwrap();
    state.append(meta(4), related_settlement.clone()).unwrap();

    // Replay preserves the S-1 reference even though E-1 shares its numeric suffix.
    let recorded = state.events().iter().map(RecordedEvent::from);
    let restored = BookState::replay(book(), members(), recorded).unwrap();
    assert_eq!(restored.events()[1].kind(), &related_record);
    assert_eq!(restored.events()[3].kind(), &related_settlement);
    assert_eq!(
        restored.events()[3].delta().amounts(),
        &two_party(q(100, 1), q(-100, 1))
    );
}

#[test]
fn allocation_modes_keep_exact_shares_and_the_payer_can_be_outside_the_split() {
    let mut state = BookState::new(book(), members()).unwrap();
    let individual =
        AllocationSpec::amounts(vec![(member(2), 800.into()), (member(3), 400.into())]).unwrap();
    let expense = ExpenseTerms::new(yen(1200), member(1), individual).unwrap();
    state
        .append(meta(1), EventKind::ExpenseRegistered { terms: expense })
        .unwrap();
    assert_eq!(
        state.balances(),
        &three_party(q(1200, 1), q(-800, 1), q(-400, 1))
    );

    let weights = AllocationSpec::ratio(vec![
        (member(1), q(1, 2)),
        (member(2), q(1, 1)),
        (member(3), q(3, 2)),
    ])
    .unwrap();
    let expense = ExpenseTerms::new(yen(1201), member(1), weights).unwrap();
    assert_eq!(
        expense.shares(),
        &three_party(q(1201, 6), q(1201, 3), q(1201, 2))
    );
    state
        .append(
            meta(2),
            EventKind::ExpenseRegistered {
                terms: equal_two(1201),
            },
        )
        .unwrap();
    assert_eq!(
        state.events()[1].delta.amounts(),
        &two_party(q(1201, 2), q(-1201, 2))
    );
}

#[test]
fn invalid_allocation_and_corrupt_saved_shares_are_rejected() {
    assert_eq!(
        AllocationSpec::equal(vec![]),
        Err(AccountingError::EmptyAllocation)
    );
    assert_eq!(
        AllocationSpec::equal(vec![member(1), member(1)]),
        Err(AccountingError::DuplicateMember)
    );
    assert_eq!(
        AllocationSpec::ratio(vec![(member(1), q(1, 3))]),
        Err(AccountingError::InvalidShare)
    );
    assert_eq!(
        AllocationSpec::amounts(vec![(member(1), (-1).into())]),
        Err(AccountingError::InvalidShare)
    );
    assert!(AllocationSpec::parse_amount_input("0").is_ok());
    assert!(AllocationSpec::parse_amount_input(&"1".repeat(101)).is_err());
    assert!(ManualBalanceAdjustment::new(member(1), member(1), yen(100)).is_err());

    for incorrect in [299, 301] {
        let allocation =
            AllocationSpec::amounts(vec![(member(1), 700.into()), (member(2), incorrect.into())])
                .unwrap();
        assert_eq!(
            ExpenseTerms::new(yen(1000), member(1), allocation),
            Err(AccountingError::AllocationTotalMismatch)
        );
    }
    let allocation = equal_two(1201).allocation().clone();
    assert_eq!(
        ExpenseTerms::restore(
            yen(1201),
            member(1),
            allocation.clone(),
            vec![(member(1), q(1201, 2)), (member(2), q(1201, 2))]
        ),
        Ok(equal_two(1201))
    );
    for shares in [
        vec![(member(1), q(1201, 2))],
        vec![(member(1), q(1201, 2)), (member(3), q(1201, 2))],
        vec![(member(1), q(600, 1)), (member(2), q(601, 1))],
    ] {
        assert_eq!(
            ExpenseTerms::restore(yen(1201), member(1), allocation.clone(), shares),
            Err(AccountingError::SavedSharesMismatch)
        );
    }
    assert_eq!(
        ExpenseTerms::restore(
            yen(1201),
            member(1),
            allocation,
            vec![(member(1), q(1201, 2)), (member(1), q(1201, 2))]
        ),
        Err(AccountingError::DuplicateMember)
    );
}

#[test]
fn corrections_and_cancellations_append_without_changing_history() {
    let mut state = BookState::new(book(), members()).unwrap();
    state
        .append(
            meta(1),
            EventKind::ExpenseRegistered {
                terms: equal_two(1000),
            },
        )
        .unwrap();
    let original = state.events()[0].clone();
    state
        .append(meta(2), correction(1, 1, equal_two(999)))
        .unwrap();
    state
        .append(meta(3), correction(1, 2, equal_two(1002)))
        .unwrap();
    assert_eq!(
        state.events()[1].delta.amounts(),
        &two_party(q(-1, 2), q(1, 2))
    );
    assert_eq!(
        state.events()[2].delta.amounts(),
        &two_party(q(3, 2), q(-3, 2))
    );
    assert_eq!(
        state.expense_status(&record(1)),
        Some(&ExpenseStatus::Active(record(3)))
    );
    assert_eq!(
        state.balances(),
        &three_party(q(501, 1), q(-501, 1), q(0, 1))
    );

    state
        .append(
            meta(4),
            adjustment(
                member(1),
                member(2),
                100,
                Some(AdjustmentReference::Record(record(1))),
            ),
        )
        .unwrap();
    assert_eq!(
        state.events()[3].delta.amounts(),
        &two_party(q(100, 1), q(-100, 1))
    );
    state.append(meta(5), cancellation(1, 3)).unwrap();
    assert_eq!(
        state.expense_status(&record(1)),
        Some(&ExpenseStatus::Cancelled(record(5)))
    );
    assert_eq!(
        state.balances(),
        &three_party(q(100, 1), q(-100, 1), q(0, 1))
    );
    state.append(meta(6), cancel_adjustment(4)).unwrap();
    assert_eq!(state.balances(), &three_party(q(0, 1), q(0, 1), q(0, 1)));
    assert_eq!(state.events()[0], original);
    assert_eq!(state.events().len(), 6);
}

#[test]
fn corrections_after_settlement_keep_exact_deltas_and_prior_events() {
    let mut state = BookState::new(book(), members()).unwrap();
    state
        .append(
            meta(1),
            EventKind::ExpenseRegistered {
                terms: terms(3, member(1), members()),
            },
        )
        .unwrap();
    settlement::close(&mut state, 1);
    let prefix = state.events().to_vec();
    state
        .append(meta(3), correction(1, 1, terms(2, member(1), members())))
        .unwrap();
    let expected = three_party(q(-2, 3), q(1, 3), q(1, 3));
    assert_eq!(state.events()[2].delta().amounts(), &expected);
    assert_eq!(state.balances(), &expected);
    assert_eq!(state.events()[0..2], prefix);

    let mut state = BookState::new(book(), members()).unwrap();
    state
        .append(
            meta(1),
            EventKind::ExpenseRegistered {
                terms: equal_two(1000),
            },
        )
        .unwrap();
    settlement::close(&mut state, 1);
    let prefix = state.events().to_vec();
    state
        .append(meta(3), correction(1, 1, equal_two(999)))
        .unwrap();
    let first_correction = state.events()[2].clone();
    state
        .append(meta(4), correction(1, 3, equal_two(1002)))
        .unwrap();
    assert_eq!(state.events()[0..2], prefix);
    assert_eq!(state.events()[2], first_correction);
    assert_eq!(
        state.events()[2].delta().amounts(),
        &two_party(q(-1, 2), q(1, 2))
    );
    assert_eq!(
        state.events()[3].delta().amounts(),
        &two_party(q(3, 2), q(-3, 2))
    );
    assert_eq!(state.balances(), &three_party(q(1, 1), q(-1, 1), q(0, 1)));
}

#[test]
fn all_five_event_kinds_reject_balanced_but_incorrect_deltas_without_mutation() {
    let mut written = BookState::new(book(), members()).unwrap();
    let mut replayed = written.clone();
    let operations = [
        EventKind::ExpenseRegistered {
            terms: equal_two(1201),
        },
        correction(1, 1, equal_two(1000)),
        adjustment(
            member(1),
            member(2),
            100,
            Some(AdjustmentReference::Record(record(1))),
        ),
        cancellation(1, 2),
        cancel_adjustment(3),
    ];
    for (index, operation) in operations.into_iter().enumerate() {
        written.append(meta(index as u64 + 1), operation).unwrap();
        let event = RecordedEvent::from(written.events().last().unwrap());
        let before = replayed.clone();
        let mut bad = event.clone();
        bad.delta[0].1 .0 += BigInt::from(1);
        bad.delta[1].1 .0 -= BigInt::from(1);
        assert_eq!(
            replayed.apply(bad),
            Err(AccountingError::SavedDeltaMismatch)
        );
        assert_eq!(replayed, before);
        replayed.apply(event).unwrap();
        assert_eq!(replayed, written);
    }
}

#[test]
fn replay_checks_history_structure_and_does_not_treat_operation_ids_as_record_ids() {
    let mut state = BookState::new(book(), members()).unwrap();
    state
        .append(
            meta(1),
            EventKind::ExpenseRegistered {
                terms: equal_two(1201),
            },
        )
        .unwrap();
    let mut second = meta(2);
    second.operation_id = meta(1).operation_id;
    state
        .append(second, correction(1, 1, equal_two(1000)))
        .unwrap();
    let third = RecordedEvent {
        meta: meta(3),
        kind: correction(1, 2, equal_two(1002)),
        delta: two_party(q(1, 1), q(-1, 1)).into_iter().collect(),
    };
    let before = state.clone();
    for (event, error) in [
        (
            RecordedEvent {
                kind: correction(1, 1, equal_two(1002)),
                ..third.clone()
            },
            AccountingError::StaleExpense,
        ),
        (
            RecordedEvent {
                kind: correction(9, 9, equal_two(1002)),
                ..third.clone()
            },
            AccountingError::UnknownRecord,
        ),
        (
            RecordedEvent {
                kind: cancel_adjustment(1),
                ..third.clone()
            },
            AccountingError::WrongRecordKind,
        ),
        (
            RecordedEvent {
                meta: meta(4),
                ..third.clone()
            },
            AccountingError::InvalidSequence,
        ),
        (
            RecordedEvent {
                meta: meta(2),
                ..third.clone()
            },
            AccountingError::InvalidSequence,
        ),
        (
            RecordedEvent {
                meta: EventMeta {
                    record_id: record(1),
                    ..meta(3)
                },
                ..third.clone()
            },
            AccountingError::DuplicateRecord,
        ),
        (
            RecordedEvent {
                meta: EventMeta {
                    book_id: BookId::parse("other").unwrap(),
                    ..meta(3)
                },
                ..third.clone()
            },
            AccountingError::WrongBook,
        ),
        (
            RecordedEvent {
                delta: vec![
                    (member(1), q(1, 1)),
                    (member(2), q(-1, 1)),
                    (member(1), q(0, 1)),
                ],
                ..third.clone()
            },
            AccountingError::DuplicateMember,
        ),
        (
            RecordedEvent {
                delta: vec![
                    (member(1), q(1, 1)),
                    (member(2), q(-1, 1)),
                    (member(4), q(0, 1)),
                ],
                ..third.clone()
            },
            AccountingError::UnknownMember,
        ),
        (
            RecordedEvent {
                delta: vec![(member(1), q(1, 1))],
                ..third.clone()
            },
            AccountingError::UnbalancedDelta,
        ),
    ] {
        assert_eq!(state.apply(event), Err(error));
        assert_eq!(state, before);
    }
    state.apply(third).unwrap();
    state.append(meta(4), cancellation(1, 3)).unwrap();
    assert_eq!(
        state.append(meta(5), cancellation(1, 3)),
        Err(AccountingError::AlreadyCancelled)
    );
    assert_eq!(
        state.append(meta(5), correction(1, 3, equal_two(1000))),
        Err(AccountingError::AlreadyCancelled)
    );
    state
        .append(meta(5), adjustment(member(1), member(2), 100, None))
        .unwrap();
    state.append(meta(6), cancel_adjustment(5)).unwrap();
    assert_eq!(
        state.append(meta(7), cancel_adjustment(5)),
        Err(AccountingError::AlreadyCancelled)
    );
    assert_eq!(
        state.append(meta(7), cancel_adjustment(6)),
        Err(AccountingError::WrongRecordKind)
    );
    let records: Vec<_> = state.events().iter().map(RecordedEvent::from).collect();
    assert_eq!(
        BookState::replay(book(), members(), records.clone()),
        Ok(state)
    );
    assert_eq!(
        BookState::replay(book(), members(), records.into_iter().rev()),
        Err(AccountingError::InvalidSequence)
    );
}

#[test]
fn replay_uses_registered_members_including_inactive_members_and_checks_zero_shares() {
    let active = member(1);
    let stopped = member(2);
    let registered = vec![active.clone(), stopped.clone()];
    let mut state = BookState::new(book(), registered.clone()).unwrap();
    state
        .append(
            meta(1),
            EventKind::ExpenseRegistered {
                terms: equal_two(1201),
            },
        )
        .unwrap();
    let records: Vec<_> = state.events().iter().map(RecordedEvent::from).collect();
    let replayed = BookState::replay(book(), registered, records.clone()).unwrap();
    assert_eq!(replayed.balances()[&stopped], q(-1201, 2));
    assert_eq!(
        BookState::replay(book(), vec![active], records),
        Err(AccountingError::UnknownMember)
    );

    let allocation =
        AllocationSpec::amounts(vec![(stopped, 100.into()), (member(4), 0.into())]).unwrap();
    let terms = ExpenseTerms::new(yen(100), member(1), allocation).unwrap();
    let before = state.clone();
    assert_eq!(
        state.apply(RecordedEvent {
            meta: meta(2),
            kind: EventKind::ExpenseRegistered { terms },
            delta: two_party(q(100, 1), q(-100, 1)).into_iter().collect(),
        }),
        Err(AccountingError::UnknownMember)
    );
    assert_eq!(state, before);
}

#[derive(Clone, Copy)]
struct ReferenceExpense {
    head: u64,
    payer: usize,
    amount: i64,
}

// A tiny exhaustive reference model in integer thirds of a yen.
fn reference_integer_targets(thirds: [i64; 3]) -> [i64; 3] {
    let mut priority = [0, 1, 2];
    priority.sort_by_key(|&i| (thirds[i] >= 0, i));
    let mut candidates = Vec::new();
    for a in -1..=1 {
        for b in -1..=1 {
            for c in -1..=1 {
                let offsets = [a, b, c];
                let targets = std::array::from_fn(|i| thirds[i] / 3 + offsets[i]);
                let errors: [i64; 3] = std::array::from_fn(|i| (thirds[i] - 3 * targets[i]).abs());
                if targets.iter().sum::<i64>() == 0 && errors.iter().all(|&error| error < 3) {
                    let loss = errors.iter().sum::<i64>();
                    let gross = targets.iter().filter(|&&target| target > 0).sum::<i64>();
                    let tie = priority.map(|i| std::cmp::Reverse(targets[i]));
                    candidates.push(((loss, gross, tie), targets));
                }
            }
        }
    }
    candidates
        .into_iter()
        .min_by_key(|&(rank, _)| rank)
        .unwrap()
        .1
}

proptest! {
    #[test]
    fn generated_history_matches_an_independent_model(
        operations in prop::collection::vec((0u8..6, 0usize..3, 1i64..5000, any::<usize>()), 1..40),
    ) {
        let people = members();
        let mut state = BookState::new(book(), people.clone()).unwrap();
        let mut expenses = BTreeMap::<u64, ReferenceExpense>::new();
        let mut adjustments = BTreeMap::<u64, (usize, usize, i64)>::new();
        let mut thirds = [0; 3];
        let mut closed = [0; 3];
        let mut pending = Vec::new();
        let mut assigned = BTreeMap::new();
        for (kind, payer, amount, selection) in operations {
            let sequence = EventSeq::after(state.last_sequence()).unwrap().get();
            if kind == 5 {
                if pending.is_empty() {
                    prop_assert!(matches!(state.plan_settlement().unwrap(), SettlementPlan::CarryOnly(_)));
                    continue;
                }
                let targets = reference_integer_targets(thirds);
                let id = SettlementId::parse(&format!("S-{sequence}")).unwrap();
                settlement::close(&mut state, sequence);
                let receipt = state.settlement(&id).unwrap();
                prop_assert_eq!(
                    receipt.details.targets.iter().map(|t| &t.record_id).collect::<Vec<_>>(),
                    pending.iter().collect::<Vec<_>>()
                );
                for target in pending.drain(..) {
                    prop_assert!(assigned.insert(target, id.clone()).is_none());
                }
                for i in 0..3 {
                    closed[i] -= targets[i] * 3;
                    thirds[i] -= targets[i] * 3;
                }
            } else {
            let kind = match kind {
                0 => {
                    expenses.insert(sequence, ReferenceExpense { head: sequence, payer, amount });
                    EventKind::ExpenseRegistered { terms: terms(amount, people[payer].clone(), people.clone()) }
                }
                1 | 2 if !expenses.is_empty() => {
                    let (&root, &old) = expenses.iter().nth(selection % expenses.len()).unwrap();
                    if kind == 1 {
                        expenses.insert(root, ReferenceExpense { head: sequence, payer, amount });
                        correction(root, old.head, terms(amount, people[payer].clone(), people.clone()))
                    } else {
                        expenses.remove(&root);
                        cancellation(root, old.head)
                    }
                }
                3 => {
                    let other = (payer + 1) % 3;
                    adjustments.insert(sequence, (payer, other, amount));
                    adjustment(people[payer].clone(), people[other].clone(), amount, None)
                }
                4 if !adjustments.is_empty() => {
                    let id = *adjustments.keys().nth(selection % adjustments.len()).unwrap();
                    adjustments.remove(&id);
                    cancel_adjustment(id)
                }
                _ => continue,
            };
            state.append(meta(sequence), kind).unwrap();
            pending.push(record(sequence));
            thirds = closed;
            for expense in expenses.values() {
                for member in &mut thirds {
                    *member -= expense.amount;
                }
                thirds[expense.payer] += 3 * expense.amount;
            }
            for &(plus, minus, yen) in adjustments.values() {
                thirds[plus] += 3 * yen;
                thirds[minus] -= 3 * yen;
            }
            }
            let expected = three_party(q(thirds[0], 3), q(thirds[1], 3), q(thirds[2], 3));
            prop_assert_eq!(state.balances(), &expected);
            for event in state.events() {
                let id = &event.meta().record_id;
                prop_assert_eq!(state.assigned_settlement(id), assigned.get(id));
            }
            for (&root, expense) in &expenses {
                let expected_head = ExpenseStatus::Active(record(expense.head));
                prop_assert_eq!(state.expense_status(&record(root)), Some(&expected_head));
            }
            let event = state.events().last().unwrap();
            prop_assert!(event.delta().amounts().values().map(ExactAmount::as_rational).sum::<BigRational>().is_zero());
            let records = state.events().iter().map(RecordedEvent::from);
            let replayed = BookState::replay(book(), people.clone(), records).unwrap();
            prop_assert_eq!(replayed, state.clone());
        }
    }

    #[test]
    fn rounding_matches_exhaustive_reference(a in -100i64..100, b in -100i64..100) {
        let thirds = [a, b, -a-b];
        let targets = reference_integer_targets(thirds);
        let before = three_party(q(thirds[0], 3), q(thirds[1], 3), q(thirds[2], 3));
        let (transfers, carry) = calculate(&before).unwrap();
        let delta = transfer_delta(&transfers).unwrap();
        let total: BigInt = transfers.iter().map(|transfer| transfer.amount().as_integer()).sum();
        prop_assert_eq!(total, BigInt::from(targets.iter().filter(|&&target| target > 0).sum::<i64>()));
        for (i, member) in members().into_iter().enumerate() {
            prop_assert_eq!(carry.get(&member).cloned().unwrap_or_else(ExactAmount::zero), q(thirds[i]-3*targets[i], 3));
            prop_assert_eq!(delta.amounts().get(&member).cloned().unwrap_or_else(ExactAmount::zero), q(-targets[i], 1));
        }
    }
}

proptest! {
    #[test]
    fn corrected_adjustment_and_void_restore_the_prior_balances(a in 1i64..1_000_000_000, b in 1i64..1_000_000_000) {
        let mut state=BookState::new(book(),members()).unwrap();
        state.append(meta(1), EventKind::ExpenseRegistered{terms:equal_two(1)}).unwrap();
        let before=state.balances().clone();
        state.append(meta(2),adjustment(member(1),member(2),a,None)).unwrap();
        let corrected=EventKind::AdjustmentCorrected { original:record(2),previous:record(2),
            adjustment:ManualBalanceAdjustment::new(member(1),member(2),yen(b)).unwrap(), reason:Reason::omitted() };
        state.append(meta(3),corrected.clone()).unwrap();
        prop_assert_eq!(state.events()[2].delta().amounts().get(&member(1)).cloned().unwrap_or_else(||q(0,1)),q(b-a,1));
        let saved=state.clone();
        prop_assert_eq!(state.append(meta(4),corrected),Err(AccountingError::StaleExpense));
        prop_assert_eq!(&state,&saved);
        // A settlement does not replace the target's active head.
        let plan=state.plan_settlement().unwrap();
        state.confirm_settlement(meta(4),SettlementId::parse("S-1").unwrap(),&plan).unwrap();
        let after_settlement=state.balances().clone();
        state.append(meta(5),EventKind::AdjustmentVoided { original:record(2),previous:record(3),reason:reason() }).unwrap();
        prop_assert_eq!(&state.events()[4].delta().amounts().get(&member(1)),&Some(&q(-b,1)));
        prop_assert_eq!(state.balances()[&member(1)].as_rational(), &(after_settlement[&member(1)].as_rational()-q(b,1).as_rational()));
        let mut without_settlement=BookState::new(book(),members()).unwrap();
        for e in &saved.events { without_settlement.apply(RecordedEvent {meta:e.meta().clone(),kind:e.kind().clone(),delta:e.delta().amounts().iter().map(|(m,a)|(m.clone(),a.clone())).collect()}).unwrap(); }
        without_settlement.append(meta(4),EventKind::AdjustmentVoided { original:record(2),previous:record(3),reason:reason() }).unwrap();
        prop_assert_eq!(without_settlement.balances(),&before);
        prop_assert_eq!(without_settlement.append(meta(5),EventKind::AdjustmentVoided { original:record(2),previous:record(3),reason:reason() }),Err(AccountingError::AlreadyCancelled));
    }
}
