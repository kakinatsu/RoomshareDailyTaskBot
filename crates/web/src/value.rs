//! 画面へ渡す、共通の値の形。画面は計算をしないので、額は表示する部分ごとの文字で渡す。

use futures_util::future::join_all;
use num_bigint::{BigInt, Sign as IntegerSign};
use roomshare_application::member::MemberDirectory;
use roomshare_application::record::{Member, Person};
use roomshare_domain::billing::BillingOccurrence;
use roomshare_domain::expense::ExpenseDate;
use roomshare_domain::member::{DiscordUserId, DisplayName};
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, ExactAmount, MemberId, PositiveYen};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Sign {
    Plus,
    Zero,
    Minus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Fraction {
    pub numerator: String,
    pub denominator: String,
}

/// 正確な額。`whole` は整数の部分、`fraction` は1円未満の端数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Amount {
    pub sign: Sign,
    pub whole: String,
    pub fraction: Option<Fraction>,
}

impl From<&ExactAmount> for Amount {
    fn from(value: &ExactAmount) -> Self {
        let value = value.as_rational();
        let sign = match value.numer().sign() {
            IntegerSign::Plus => Sign::Plus,
            IntegerSign::NoSign => Sign::Zero,
            IntegerSign::Minus => Sign::Minus,
        };
        let rest = value.fract();
        Self {
            sign,
            whole: value.to_integer().magnitude().to_string(),
            fraction: (!value.is_integer()).then(|| Fraction {
                numerator: rest.numer().magnitude().to_string(),
                denominator: rest.denom().to_string(),
            }),
        }
    }
}

impl From<&PositiveYen> for Amount {
    fn from(value: &PositiveYen) -> Self {
        (&ExactAmount::from_yen(value)).into()
    }
}

/// `most` を100とした割合（切り捨て）。棒の長さにだけ使う。
pub(crate) fn percent(value: &ExactAmount, most: &ExactAmount) -> u8 {
    if most.is_zero() {
        return 0;
    }
    let ratio = value.as_rational() / most.as_rational() * BigInt::from(100);
    u8::try_from(ratio.to_integer()).unwrap_or(0)
}

/// 日本時間の日付（`YYYY-MM-DD`）と時刻（`HH:MM`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Moment {
    pub day: String,
    pub time: String,
}

impl Moment {
    pub(crate) fn of(at: Timestamp) -> Option<Self> {
        let jst = at.jst_datetime()?;
        Some(Self {
            day: ExpenseDate::day_of(at)?.to_string(),
            time: format!("{:02}:{:02}", jst.hour, jst.minute),
        })
    }
}

/// 請求の対象の月（`YYYY-MM`）。1か月ごとなら `first` と `last` は同じ。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Months {
    pub first: String,
    pub last: String,
}

impl Months {
    pub(crate) fn of(occurrence: BillingOccurrence) -> Option<Self> {
        let last = occurrence
            .month
            .advance(occurrence.interval.get().checked_sub(1)?)
            .ok()?;
        Some(Self {
            first: occurrence.month.to_string(),
            last: last.to_string(),
        })
    }
}

/// 操作した人。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Who {
    Named { name: String },
    Recurring,
    Unknown,
}

/// 名前の分かる人。
pub(crate) struct People {
    pub members: Vec<Member>,
    outsiders: BTreeMap<DiscordUserId, Outsider>,
}

/// 会計メンバーでない人の、今の Discord の名前。
struct Outsider {
    name: DisplayName,
    username: String,
}

impl People {
    /// 会計メンバーの名前だけを出すとき。
    pub fn members_only(members: impl Into<Vec<Member>>) -> Self {
        Self {
            members: members.into(),
            outsiders: BTreeMap::new(),
        }
    }

    /// `shown` のうち会計メンバーでない人の名前を、Discord から取る。取れなかった人は、名前の分からない人になる。
    pub async fn read(
        members: Vec<Member>,
        shown: impl IntoIterator<Item = Actor>,
        directory: &impl MemberDirectory,
    ) -> Self {
        let unknown: BTreeSet<_> = shown
            .into_iter()
            .filter_map(|actor| match actor {
                Actor::Member(id) => member_of(&members, id).is_none().then_some(id),
                Actor::Recurring => None,
            })
            .collect();
        let outsiders = join_all(unknown.into_iter().map(async |id| {
            let profile = directory.profile(id).await.ok()??;
            Some((
                id,
                Outsider {
                    name: profile.display_name().ok()?,
                    username: profile.username,
                },
            ))
        }))
        .await;
        Self {
            members,
            outsiders: outsiders.into_iter().flatten().collect(),
        }
    }
}

#[cfg(test)]
impl People {
    pub fn with_outsiders(mut self, outsiders: &[(&str, &str, &str)]) -> Self {
        for (id, name, username) in outsiders {
            self.outsiders.insert(
                DiscordUserId::parse(id).unwrap(),
                Outsider {
                    name: DisplayName::parse(name).unwrap(),
                    username: (*username).into(),
                },
            );
        }
        self
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity<'a> {
    Member(&'a MemberId),
    Outsider(DiscordUserId),
}

/// 画面に出る人の名前。違う人が同じ名前で出るときだけ、会計メンバーには固定IDを、ほかの人には Discord のユーザー名を添える。
pub(crate) struct Names<'a> {
    people: &'a People,
    shown: BTreeMap<&'a DisplayName, BTreeSet<Identity<'a>>>,
}

impl<'a> Names<'a> {
    /// `shown` は、その画面に出る人。操作した人は `actors` で渡す。
    pub fn new(
        people: &'a People,
        shown: impl IntoIterator<Item = (&'a MemberId, &'a DisplayName)>,
        actors: impl IntoIterator<Item = Actor>,
    ) -> Self {
        let mut names: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for (id, name) in shown {
            names.entry(name).or_default().insert(Identity::Member(id));
        }
        for actor in actors {
            let Actor::Member(id) = actor else { continue };
            let (name, identity) = if let Some(member) = member_of(&people.members, id) {
                (member.name(), Identity::Member(member.id()))
            } else if let Some(outsider) = people.outsiders.get(&id) {
                (&outsider.name, Identity::Outsider(id))
            } else {
                continue;
            };
            names.entry(name).or_default().insert(identity);
        }
        Self {
            people,
            shown: names,
        }
    }

    fn is_shared(&self, name: &DisplayName) -> bool {
        self.shown.get(name).is_some_and(|who| who.len() > 1)
    }

    pub fn of(&self, id: &MemberId, name: &DisplayName) -> String {
        if self.is_shared(name) {
            format!("{}（{}）", name.as_str(), id.as_str())
        } else {
            name.as_str().into()
        }
    }

    pub fn person(&self, person: &Person) -> String {
        self.of(person.id(), person.name())
    }

    /// 停止中の人には、その状態を添える。
    pub fn member(&self, member: &Member) -> String {
        let (id, name) = (member.id(), member.name());
        match (member.is_active(), self.is_shared(name)) {
            (true, _) => self.of(id, name),
            (false, true) => format!("{}（{}・停止中）", name.as_str(), id.as_str()),
            (false, false) => format!("{}（停止中）", name.as_str()),
        }
    }

    /// 操作した人は、会計メンバーの今の名前か、今の Discord の名前で出す。
    pub fn who(&self, actor: Actor) -> Who {
        let Actor::Member(id) = actor else {
            return Who::Recurring;
        };
        let name = if let Some(member) = member_of(&self.people.members, id) {
            self.of(member.id(), member.name())
        } else if let Some(Outsider { name, username }) = self.people.outsiders.get(&id) {
            if self.is_shared(name) {
                format!("{}（{username}）", name.as_str())
            } else {
                name.as_str().into()
            }
        } else {
            return Who::Unknown;
        };
        Who::Named { name }
    }
}

fn member_of(members: &[Member], id: DiscordUserId) -> Option<&Member> {
    members.iter().find(|m| m.discord() == Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomshare_domain::member::Participation;

    fn amount(numerator: i64, denominator: i64) -> ExactAmount {
        ExactAmount::new(numerator.into(), denominator.into()).unwrap()
    }

    #[test]
    fn 額は符号と整数と端数に分け_丸めずに渡す() {
        for (n, d, sign, whole, fraction) in [
            (0, 1, Sign::Zero, "0", None),
            (1500, 1, Sign::Plus, "1500", None),
            (-1500, 1, Sign::Minus, "1500", None),
            (3201, 2, Sign::Plus, "1600", Some(("1", "2"))),
            (-3202, 3, Sign::Minus, "1067", Some(("1", "3"))),
            (-1, 3, Sign::Minus, "0", Some(("1", "3"))),
        ] {
            assert_eq!(
                Amount::from(&amount(n, d)),
                Amount {
                    sign,
                    whole: whole.into(),
                    fraction: fraction.map(|(n, d)| Fraction {
                        numerator: n.into(),
                        denominator: d.into()
                    }),
                },
                "{n}/{d}"
            );
        }
    }

    #[test]
    fn 棒の長さはいちばん多い額を100にする() {
        for (value, most, expected) in
            [(6130, 6130, 100), (5260, 6130, 85), (1, 6130, 0), (0, 0, 0)]
        {
            assert_eq!(percent(&amount(value, 1), &amount(most, 1)), expected);
        }
    }

    fn member(id: &str, name: &str, discord: &str, participation: Participation) -> Member {
        Member::new(
            MemberId::parse(id).unwrap(),
            DisplayName::parse(name).unwrap(),
            Some(DiscordUserId::parse(discord).unwrap()),
            participation,
        )
    }

    #[test]
    fn 違う人が同じ名前で画面に出るときだけ_固定idを添える() {
        let members = [
            member("M-1", "あおい", "1", Participation::Active),
            member("M-2", "あおい", "2", Participation::Inactive),
            member("M-3", "ひなた", "3", Participation::Inactive),
        ];
        let people = People::members_only(members.clone());
        let shown = |count: usize| members.iter().take(count).map(|m| (m.id(), m.name()));
        let label = |names: &Names<'_>| members.each_ref().map(|m| names.member(m));

        assert_eq!(
            label(&Names::new(&people, shown(3), [])),
            ["あおい（M-1）", "あおい（M-2・停止中）", "ひなた（停止中）"]
        );
        // 同じ名前の人がいても、画面に出なければ添えない。同じ人が2度出ても添えない。
        let once = Names::new(&people, shown(1).chain(shown(1)), []);
        assert_eq!(once.member(&members[0]), "あおい");
        // 操作した人も、画面に出る人に入る。
        let acted = Actor::Member(DiscordUserId::parse("2").unwrap());
        let names = Names::new(&people, shown(1), [acted]);
        assert_eq!(names.member(&members[0]), "あおい（M-1）");
        assert_eq!(
            names.who(acted),
            Who::Named {
                name: "あおい（M-2）".into()
            }
        );
    }

    #[test]
    fn 操作した人は会計メンバーの今の名前で出し_分からなければ不明とする() {
        let people = People::members_only([member("M-1", "あおい", "1", Participation::Inactive)]);
        let names = Names::new(&people, [], []);
        let who = |n: &str| names.who(Actor::Member(DiscordUserId::parse(n).unwrap()));
        assert_eq!(
            who("1"),
            Who::Named {
                name: "あおい".into()
            }
        );
        assert_eq!(who("2"), Who::Unknown);
        assert_eq!(names.who(Actor::Recurring), Who::Recurring);
    }

    #[test]
    fn 会計メンバーでない人は_discordの名前で出し_同じ名前の人がいればユーザー名を添える() {
        let people = People::members_only([member("M-1", "あおい", "1", Participation::Active)])
            .with_outsiders(&[
                ("2", "あおい", "aoi_2"),
                ("3", "あおい", "aoi_3"),
                ("4", "みなと", "minato"),
            ]);
        let actors = ["1", "2", "3", "4"].map(|n| Actor::Member(DiscordUserId::parse(n).unwrap()));
        let named = |names: &Names<'_>, actor| match names.who(actor) {
            Who::Named { name } => name,
            Who::Recurring | Who::Unknown => String::new(),
        };
        let all = Names::new(&people, [], actors);
        assert_eq!(
            actors.map(|actor| named(&all, actor)),
            [
                "あおい（M-1）",
                "あおい（aoi_2）",
                "あおい（aoi_3）",
                "みなと"
            ]
        );
        let alone = Names::new(&people, [], actors.get(1).copied());
        assert_eq!(actors.get(1).map(|a| named(&alone, *a)).unwrap(), "あおい");
    }
}
