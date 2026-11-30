use super::tables::*;
use crate::record::{exact, invalid, member_id, time};
use roomshare_application::record::Member;
use roomshare_application::{ids::SessionId, settlement::Plan};
use roomshare_domain::time::Timestamp;
use roomshare_domain::{member::DiscordUserId, revision::EventSeq};
use roomshare_domain::{PositiveYen, SettlementId, SettlementTransfer};
use std::num::NonZeroU32;
fn samples() -> Vec<Plan> {
    vec![
        Plan {
            rule_version: NonZeroU32::new(1).unwrap(),
            previous: None,
            through: EventSeq::new(2),
            targets: vec![EventSeq::new(1).unwrap(), EventSeq::new(2).unwrap()],
            before: vec![
                (member_id("M-1").unwrap(), exact("23", "4").unwrap()),
                (member_id("M-2").unwrap(), exact("-7", "2").unwrap()),
                (member_id("M-3").unwrap(), exact("-19", "4").unwrap()),
                (member_id("M-4").unwrap(), exact("5", "2").unwrap()),
            ],
            carry: vec![
                (member_id("M-1").unwrap(), exact("-1", "4").unwrap()),
                (member_id("M-2").unwrap(), exact("-1", "2").unwrap()),
                (member_id("M-3").unwrap(), exact("1", "4").unwrap()),
                (member_id("M-4").unwrap(), exact("1", "2").unwrap()),
            ],
            transfers: vec![
                SettlementTransfer::new(
                    member_id("M-3").unwrap(),
                    member_id("M-1").unwrap(),
                    PositiveYen::new(5.into()).unwrap(),
                )
                .unwrap(),
                SettlementTransfer::new(
                    member_id("M-2").unwrap(),
                    member_id("M-4").unwrap(),
                    PositiveYen::new(2.into()).unwrap(),
                )
                .unwrap(),
                SettlementTransfer::new(
                    member_id("M-2").unwrap(),
                    member_id("M-1").unwrap(),
                    PositiveYen::new(1.into()).unwrap(),
                )
                .unwrap(),
            ],
            members: vec![
                Member::new(
                    member_id("M-1").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人1").unwrap(),
                    DiscordUserId::parse("1"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-2").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人2").unwrap(),
                    DiscordUserId::parse("2"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-3").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人3").unwrap(),
                    DiscordUserId::parse("3"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-4").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人4").unwrap(),
                    DiscordUserId::parse("4"),
                    roomshare_domain::member::Participation::Active,
                ),
            ],
            previous_at: None,
            latest_expense_at: Some(time(1002).unwrap()),
        },
        Plan {
            rule_version: NonZeroU32::new(1).unwrap(),
            previous: Some((
                SettlementId::parse("S-1").unwrap(),
                EventSeq::new(2).unwrap(),
            )),
            through: EventSeq::new(3),
            targets: vec![EventSeq::new(3).unwrap()],
            before: vec![
                (member_id("M-2").unwrap(), exact("1", "2").unwrap()),
                (member_id("M-3").unwrap(), exact("-1", "2").unwrap()),
            ],
            carry: vec![
                (member_id("M-2").unwrap(), exact("1", "2").unwrap()),
                (member_id("M-3").unwrap(), exact("-1", "2").unwrap()),
            ],
            transfers: vec![],
            members: vec![
                Member::new(
                    member_id("M-1").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人1").unwrap(),
                    DiscordUserId::parse("1"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-2").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人2").unwrap(),
                    DiscordUserId::parse("2"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-3").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人3").unwrap(),
                    DiscordUserId::parse("3"),
                    roomshare_domain::member::Participation::Active,
                ),
            ],
            previous_at: Some(time(2002).unwrap()),
            latest_expense_at: Some(time(1003).unwrap()),
        },
        Plan {
            rule_version: NonZeroU32::new(1).unwrap(),
            previous: None,
            through: EventSeq::new(4),
            targets: vec![],
            before: vec![
                (member_id("M-2").unwrap(), exact("1", "2").unwrap()),
                (member_id("M-3").unwrap(), exact("-1", "2").unwrap()),
            ],
            carry: vec![
                (member_id("M-2").unwrap(), exact("1", "2").unwrap()),
                (member_id("M-3").unwrap(), exact("-1", "2").unwrap()),
            ],
            transfers: vec![],
            members: vec![
                Member::new(
                    member_id("M-1").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人1").unwrap(),
                    DiscordUserId::parse("1"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-2").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人2").unwrap(),
                    DiscordUserId::parse("2"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-3").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人3").unwrap(),
                    DiscordUserId::parse("3"),
                    roomshare_domain::member::Participation::Active,
                ),
            ],
            previous_at: Some(time(2004).unwrap()),
            latest_expense_at: None,
        },
        Plan {
            rule_version: NonZeroU32::new(1).unwrap(),
            previous: None,
            through: EventSeq::new(0),
            targets: vec![],
            before: vec![],
            carry: vec![],
            transfers: vec![],
            members: vec![
                Member::new(
                    member_id("M-1").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人1").unwrap(),
                    DiscordUserId::parse("1"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-2").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人2").unwrap(),
                    DiscordUserId::parse("2"),
                    roomshare_domain::member::Participation::Active,
                ),
                Member::new(
                    member_id("M-3").unwrap(),
                    roomshare_domain::member::DisplayName::parse("人3").unwrap(),
                    DiscordUserId::parse("3"),
                    roomshare_domain::member::Participation::Active,
                ),
            ],
            previous_at: None,
            latest_expense_at: None,
        },
    ]
}
#[test]
fn 案の名簿と精算前の残高と繰越は_それぞれの順で読み戻せる() {
    for mut plan in samples() {
        plan.members.reverse();
        plan.before.reverse();
        let id = SessionId::from_bytes([1; 16]);
        let previous = plan
            .previous
            .as_ref()
            .map(|(id, seq)| SettlementRow {
                no: id.as_str().strip_prefix("S-").unwrap().parse().unwrap(),
                seq: seq.get(),
                plan: "previous".into(),
            })
            .into_iter()
            .collect::<Vec<_>>();
        let (row, balances, transfers, targets) = PlanRow::encode(
            &id,
            DiscordUserId::parse("1001").unwrap(),
            Timestamp::from_unix_millis(600000).unwrap(),
            7,
            &plan,
        )
        .unwrap();
        assert_eq!(
            row.decode(&balances, &transfers, &targets, &previous)
                .map(|p| p.plan),
            Ok(plan)
        );
    }
}
#[test]
fn 繰越の分母が0なら_案を読まない() {
    let plan = samples().remove(0);
    let id = SessionId::from_bytes([1; 16]);
    let (row, mut balances, transfers, targets) = PlanRow::encode(
        &id,
        DiscordUserId::parse("1001").unwrap(),
        time(1000).unwrap(),
        0,
        &plan,
    )
    .unwrap();
    balances[0].carry_d = Some("0".into());
    assert_eq!(
        row.decode(&balances, &transfers, &targets, &[]),
        Err(invalid())
    );
}
