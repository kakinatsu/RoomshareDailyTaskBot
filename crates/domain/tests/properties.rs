#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "試験では生成した前提が崩れた時点で停止して反例を残す"
)]

use num_rational::BigRational;
use num_traits::{Signed, Zero};
use proptest::prelude::*;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
struct ExpenseInput {
    total: u32,
    weights: Vec<u32>,
    cuts: Vec<u32>,
    order: Vec<u64>,
    payer: usize,
}

fn expense_input(max_count: usize) -> impl Strategy<Value = ExpenseInput> {
    (1usize..=max_count).prop_flat_map(|count| {
        (
            1u32..=1_000_000_000,
            prop::collection::vec(1u32..=1000, count),
            prop::collection::vec(any::<u32>(), count - 1),
            prop::collection::vec(any::<u64>(), count),
            0usize..count,
        )
            .prop_map(|(total, weights, cuts, order, payer)| ExpenseInput {
                total,
                weights,
                cuts,
                order,
                payer,
            })
    })
}

fn member(number: usize) -> MemberId {
    MemberId::parse(&format!("M-{number}")).unwrap()
}

fn people(count: usize) -> Vec<MemberId> {
    (1..=count).map(member).collect()
}

fn book(count: usize) -> BookState {
    BookState::new(BookId::parse("properties").unwrap(), people(count)).unwrap()
}

fn yen(amount: u32) -> PositiveYen {
    PositiveYen::parse_input(&amount.to_string()).unwrap()
}

impl ExpenseInput {
    fn individual(&self) -> Vec<u32> {
        let mut cuts: Vec<_> = self.cuts.iter().map(|cut| cut % (self.total + 1)).collect();
        cuts.extend([0, self.total]);
        cuts.sort();
        cuts.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }

    fn indices(&self, shuffled: bool) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.weights.len()).collect();
        if shuffled {
            indices.sort_by_key(|&index| self.order[index]);
        }
        indices
    }

    fn terms(&self, method: u8, payer: MemberId, shuffled: bool) -> ExpenseTerms {
        let indices = self.indices(shuffled);
        let allocation = match method {
            0 => AllocationSpec::equal(indices.iter().map(|&i| member(i + 1)).collect()),
            1 => AllocationSpec::ratio(
                indices
                    .iter()
                    .map(|&i| {
                        (
                            member(i + 1),
                            ExactAmount::parse_ratio_input(&self.weights[i].to_string()).unwrap(),
                        )
                    })
                    .collect(),
            ),
            2 => {
                let amounts = self.individual();
                AllocationSpec::amounts(
                    indices
                        .iter()
                        .map(|&i| {
                            (
                                member(i + 1),
                                AllocationSpec::parse_amount_input(&amounts[i].to_string())
                                    .unwrap(),
                            )
                        })
                        .collect(),
                )
            }
            _ => panic!("生成する分け方は均等・比率・個別金額だけ"),
        }
        .unwrap();
        ExpenseTerms::new(yen(self.total), payer, allocation).unwrap()
    }
}

fn meta(state: &BookState) -> EventMeta {
    let sequence = EventSeq::after(state.last_sequence()).unwrap().get();
    EventMeta {
        book_id: state.book_id().clone(),
        sequence: EventSeq::new(sequence).unwrap(),
        record_id: RecordId::parse(&format!("E-{sequence}")).unwrap(),
        operation_id: OperationId::parse(&format!("operation-{sequence}")).unwrap(),
        actor: Actor::Member(roomshare_domain::member::DiscordUserId::parse("123").unwrap()),
        recorded_at: Timestamp::from_signed_unix_millis(i64::try_from(sequence).unwrap()),
        occurred_at: Timestamp::from_signed_unix_millis(0),
    }
}

fn append(state: &mut BookState, kind: EventKind) -> RecordId {
    let meta = meta(state);
    let id = meta.record_id.clone();
    state.append(meta, kind).unwrap();
    id
}

fn reason() -> Reason {
    Reason::new(None, "入力を変更する".into()).unwrap()
}

fn adjustment(increase: usize, decrease: usize, amount: u32) -> ManualBalanceAdjustment {
    ManualBalanceAdjustment::new(member(increase), member(decrease), yen(amount)).unwrap()
}

fn register_adjustment(state: &mut BookState, terms: ManualBalanceAdjustment) -> RecordId {
    append(
        state,
        EventKind::BalanceAdjusted {
            adjustment: terms,
            reference: None,
            reason: reason(),
        },
    )
}

fn sum(amounts: &BTreeMap<MemberId, ExactAmount>) -> BigRational {
    amounts.values().map(ExactAmount::as_rational).sum()
}

fn apply_transfers(
    before: &BTreeMap<MemberId, ExactAmount>,
    transfers: &[SettlementTransfer],
) -> BTreeMap<MemberId, ExactAmount> {
    let mut result = before.clone();
    for transfer in transfers {
        let amount = ExactAmount::from_yen(transfer.amount());
        let sender = result.get_mut(transfer.sender()).unwrap();
        *sender = sender.plus(&amount);
        let receiver = result.get_mut(transfer.receiver()).unwrap();
        *receiver = receiver.minus(&amount);
    }
    result
}

fn sparse(amounts: BTreeMap<MemberId, ExactAmount>) -> BTreeMap<MemberId, ExactAmount> {
    amounts
        .into_iter()
        .filter(|(_, amount)| !amount.is_zero())
        .collect()
}

proptest! {
    #[test]
    fn 均等でも比率でも個別金額でも負担の合計は総額に一致する(input in expense_input(10)) {
        for method in 0..3 {
            let terms = input.terms(method, member(input.payer + 1), false);
            prop_assert_eq!(sum(terms.shares()), BigRational::from_integer(input.total.into()));
        }
    }

    #[test]
    fn 支払者を負担者に含めても含めなくても立替一件の残高変化の合計は零(input in expense_input(9)) {
        let count = input.weights.len();
        for payer in [member(input.payer + 1), member(count + 1)] {
            for method in 0..3 {
                let mut state = book(count + 1);
                append(&mut state, EventKind::ExpenseRegistered { terms: input.terms(method, payer.clone(), false) });
                prop_assert_eq!(sum(state.events().last().unwrap().delta().amounts()), BigRational::zero());
            }
        }
    }

    #[test]
    fn 残高調整一件の全員の残高変化の合計は零(
        count in 2usize..=10, first in any::<usize>(), offset in 1usize..10, amount in 1u32..=1_000_000_000,
    ) {
        let first = first % count;
        let second = (first + 1 + offset % (count - 1)) % count;
        let mut state = book(count);
        register_adjustment(&mut state, adjustment(first + 1, second + 1, amount));
        prop_assert_eq!(sum(state.events().last().unwrap().delta().amounts()), BigRational::zero());
    }

    #[test]
    fn 立替と訂正と取消と調整を任意の順に積んでも各時点の残高合計は零(
        input in expense_input(10),
        operations in prop::collection::vec((0u8..6, any::<usize>(), 1u32..=1_000_000_000, 0u8..3), 0..=50),
    ) {
        let count = input.weights.len();
        let mut state = book(count);
        let mut expenses = Vec::<(RecordId, RecordId)>::new();
        let mut adjustments = Vec::<(RecordId, RecordId, usize, usize)>::new();
        prop_assert_eq!(sum(state.balances()), BigRational::zero());
        for (kind, selection, amount, method) in operations {
            let payer = selection % count + 1;
            let mut next = input.clone();
            next.total = amount;
            match kind {
                1 | 2 if !expenses.is_empty() => {
                    let index = selection % expenses.len();
                    let (original, previous) = expenses[index].clone();
                    if kind == 1 {
                        let id = append(&mut state, EventKind::ExpenseCorrected {
                            original, previous, terms: next.terms(method, member(payer), false), reason: reason(),
                        });
                        expenses[index].1 = id;
                    } else {
                        append(&mut state, EventKind::ExpenseCancelled { original, previous, reason: reason() });
                        expenses.remove(index);
                    }
                }
                3 if count > 1 => {
                    let other = payer % count + 1;
                    let id = register_adjustment(&mut state, adjustment(payer, other, amount));
                    adjustments.push((id.clone(), id, payer, other));
                }
                4 | 5 if !adjustments.is_empty() => {
                    let index = selection % adjustments.len();
                    let (original, previous, increase, decrease) = adjustments[index].clone();
                    if kind == 4 {
                        let id = append(&mut state, EventKind::AdjustmentCorrected {
                            original, previous, adjustment: adjustment(increase, decrease, amount), reason: reason(),
                        });
                        adjustments[index].1 = id;
                    } else {
                        append(&mut state, EventKind::AdjustmentVoided { original, previous, reason: reason() });
                        adjustments.remove(index);
                    }
                }
                _ => {
                    let id = append(&mut state, EventKind::ExpenseRegistered { terms: next.terms(method, member(payer), false) });
                    expenses.push((id.clone(), id));
                }
            }
            prop_assert_eq!(sum(state.balances()), BigRational::zero());
        }
    }

    #[test]
    fn 何度訂正しても立替の取消後はその記録がなかった残高に戻る(
        input in expense_input(10), method in 0u8..3,
        corrections in prop::collection::vec((1u32..=1_000_000_000, 0u8..3, any::<usize>()), 0..=10),
    ) {
        let count = input.weights.len();
        let mut state = book(count);
        append(&mut state, EventKind::ExpenseRegistered { terms: input.terms(1, member(1), false) });
        let original = append(&mut state, EventKind::ExpenseRegistered { terms: input.terms(method, member(input.payer + 1), false) });
        let mut previous = original.clone();
        for (total, method, payer) in corrections {
            let mut corrected = input.clone();
            corrected.total = total;
            previous = append(&mut state, EventKind::ExpenseCorrected {
                original: original.clone(), previous, terms: corrected.terms(method, member(payer % count + 1), false), reason: reason(),
            });
        }
        // 対象記録より後の無関係な立替も、取消で消えてはいけない。
        append(&mut state, EventKind::ExpenseRegistered { terms: input.terms(2, member(count), false) });
        append(&mut state, EventKind::ExpenseCancelled { original, previous, reason: reason() });
        let mut without = book(count);
        append(&mut without, EventKind::ExpenseRegistered { terms: input.terms(1, member(1), false) });
        append(&mut without, EventKind::ExpenseRegistered { terms: input.terms(2, member(count), false) });
        prop_assert_eq!(state.balances(), without.balances());
    }

    #[test]
    fn 何度訂正しても残高調整の取消後はその記録がなかった残高に戻る(
        amount in 1u32..=1_000_000_000,
        corrections in prop::collection::vec(1u32..=1_000_000_000, 0..=10),
    ) {
        let mut state = book(3);
        register_adjustment(&mut state, adjustment(1, 3, amount));
        let original = register_adjustment(&mut state, adjustment(1, 2, amount));
        let mut previous = original.clone();
        for amount in corrections {
            previous = append(&mut state, EventKind::AdjustmentCorrected {
                original: original.clone(), previous, adjustment: adjustment(1, 2, amount), reason: reason(),
            });
        }
        register_adjustment(&mut state, adjustment(2, 3, amount));
        append(&mut state, EventKind::AdjustmentVoided { original, previous, reason: reason() });
        let mut without = book(3);
        register_adjustment(&mut without, adjustment(1, 3, amount));
        register_adjustment(&mut without, adjustment(2, 3, amount));
        prop_assert_eq!(state.balances(), without.balances());
    }

    #[test]
    fn 割り勘の入力を並べ替えても人ごとの負担と残高と精算案は同じ(input in expense_input(10)) {
        let count = input.weights.len();
        for method in 0..3 {
            let payer = member(input.payer + 1);
            let terms = input.terms(method, payer.clone(), false);
            let reordered = input.terms(method, payer, true);
            prop_assert_eq!(terms.shares(), reordered.shares());
            let mut original = book(count);
            let members = input.indices(true).into_iter().map(|i| member(i + 1)).collect();
            let mut shuffled = BookState::new(original.book_id().clone(), members).unwrap();
            append(&mut original, EventKind::ExpenseRegistered { terms });
            append(&mut shuffled, EventKind::ExpenseRegistered { terms: reordered });
            prop_assert_eq!(original.balances(), shuffled.balances());
            prop_assert_eq!(original.plan_settlement(), shuffled.plan_settlement());
        }
    }

    #[test]
    fn 整数残高の精算案を送ると全員零になり送金は正額で人数より少ない(
        count in 1usize..=10,
        operations in prop::collection::vec((any::<usize>(), any::<usize>(), 1u32..=1_000_000_000), 0..=50),
    ) {
        let mut state = book(count);
        for (first, offset, amount) in operations {
            if count > 1 {
                let first = first % count;
                let second = (first + 1 + offset % (count - 1)) % count;
                register_adjustment(&mut state, adjustment(first + 1, second + 1, amount));
            }
        }
        match state.plan_settlement().unwrap() {
            SettlementPlan::CarryOnly(carry) => {
                prop_assert!(state.events().is_empty(), "未精算の調整があるので精算案を作る");
                prop_assert_eq!(carry, BTreeMap::new());
                prop_assert_eq!(state.balances(), &people(count).into_iter().map(|m| (m, ExactAmount::zero())).collect());
            }
            SettlementPlan::Ready(details) => {
                prop_assert!(details.transfers.len() < count);
                prop_assert!(details.transfers.iter().all(|t| t.amount().as_integer().is_positive()));
                let after = apply_transfers(state.balances(), &details.transfers);
                prop_assert_eq!(after, people(count).into_iter().map(|m| (m, ExactAmount::zero())).collect());
                prop_assert_eq!(details.carry, Vec::new());
            }
        }
    }

    #[test]
    fn 分数残高の精算案を送ると残高は一円未満の繰越に一致し合計は零(
        input in expense_input(10), method in 0u8..3,
    ) {
        let count = input.weights.len();
        let mut state = book(count);
        append(&mut state, EventKind::ExpenseRegistered { terms: input.terms(method, member(input.payer + 1), false) });
        let SettlementPlan::Ready(details) = state.plan_settlement().unwrap() else {
            return Err(TestCaseError::fail("未精算の立替があるので精算案を作る"));
        };
        prop_assert!(details.transfers.len() < count);
        prop_assert!(details.transfers.iter().all(|t| t.amount().as_integer().is_positive()));
        let after = apply_transfers(state.balances(), &details.transfers);
        prop_assert_eq!(sum(&after), BigRational::zero());
        prop_assert!(after.values().all(|a| a.as_rational().abs() < BigRational::from_integer(1.into())));
        prop_assert_eq!(sparse(after.clone()), details.carry.iter().cloned().collect());
        append(&mut state, EventKind::SettlementConfirmed {
            id: SettlementId::parse("S-1").unwrap(), details: Box::new(details),
        });
        prop_assert_eq!(state.balances(), &after);
    }
}

#[test]
fn 個別金額に零円を含めても一円と十億円の負担合計は総額に一致する() {
    for total in [1, 1_000_000_000] {
        let input = ExpenseInput {
            total,
            weights: vec![1; 10],
            cuts: vec![0; 9],
            order: vec![0; 10],
            payer: 0,
        };
        let terms = input.terms(2, member(1), false);
        assert_eq!(terms.shares().get(&member(1)), Some(&ExactAmount::zero()));
        assert_eq!(sum(terms.shares()), BigRational::from_integer(total.into()));
    }
}
