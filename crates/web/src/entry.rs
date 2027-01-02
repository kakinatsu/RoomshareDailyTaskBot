//! 立替を登録・訂正・取消する画面。打っている間の計算、前の立替の呼び出し、確定。

use crate::ledger::{
    balances, line, shown_in_line, shown_members, Balance, Line, ReasonChoice, Split,
};
use crate::value::{Amount, Names, People};
use roomshare_application::error::{
    invalid_data, AdjustmentError, AppError, BotError, ChangeError, FormError, SettlementError,
    StorageError,
};
use roomshare_application::ids::SessionId;
use roomshare_application::record::entry::{
    self, Action, MembersVersion, Revision, Seen, Submission,
};
use roomshare_application::record::overview::{Item, Kind, Overview, Record, Search};
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::{AppResult, Change, Delivery, Member, Preview, RecordForm};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::{
    AmountsRest, ExpenseDate, ExpenseForm, ExpenseInputError, TermsError,
};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, ExactAmount, MemberId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 件名を打ったときに出す、前の立替の数。
const PAST_SHOWN: usize = 10;

/// 立替の入力。打たれたままの文字で受け取る。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ExpenseInput {
    pub terms: TermsInput,
    /// 立替日（`YYYY-MM-DD`）。
    pub day: String,
    pub memo: String,
}

/// 立替の入力のうち、前の立替から呼び出せるもの。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TermsInput {
    pub title: String,
    pub amount: String,
    /// 支払った人。選んでいなければ空。
    pub payer: String,
    pub split: Split,
    /// 負担する人。
    pub shares: Vec<ShareInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ShareInput {
    pub member: String,
    /// 分け方が金額なら額、比率なら比率。均等では使わない。
    pub value: String,
}

/// 新しい立替の、はじめの入力と、人の候補。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NewExpense {
    /// 会計メンバーの版。登録するときに、そのまま送り返す。
    pub members_version: u64,
    /// 参加中の人、停止中の人の順。
    pub members: Vec<Candidate>,
    pub input: ExpenseInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Candidate {
    pub member: String,
    pub name: String,
}

/// 入力の途中の計算。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ExpensePreview {
    /// 会計メンバーごと。まだ計算できなければ `null`。
    pub rows: Option<Vec<PreviewRow>>,
    /// 一人ずつ金額を決めるときの、残りの額。
    pub rest: Option<Rest>,
    /// 定期支払いの、前の回との差。
    pub difference: Option<Amount>,
    /// 登録できない理由。最初に見つかった1つ。
    pub problem: Option<InputProblem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PreviewRow {
    pub member: String,
    /// 負担しない人は 0。
    pub share: Amount,
    /// 今の貸し借り。
    pub before: Amount,
    /// 確定した後の貸し借り。
    pub after: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Rest {
    /// 決めた額が総額より多ければ、負になる。
    pub amount: Amount,
    /// 残りの額を入れれば、ちょうど分け終わる人。
    pub last: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum InputProblem {
    Title,
    Amount,
    Payer,
    Participants,
    Ratios,
    Amounts,
    /// 一人ずつの額の合計が、総額と合わない。
    Mismatch,
    Day,
    Memo,
    /// 訂正で、変えたところがない。
    Unchanged,
    /// 何か月ごとか。
    Interval,
    /// 定期支払いの、最初の回の対象の月。
    FirstMonth,
    /// 定期支払いの、最初の予定日。
    FirstDay,
}

/// 前に登録した立替。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PastExpense {
    pub line: Line,
    pub terms: TermsInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RegisterExpense {
    /// 入力を始めるときに作る ID。16バイトの乱数を、URL で使える Base64（パディングなし）で書く。
    pub operation: String,
    pub members_version: u64,
    pub input: ExpenseInput,
}

/// 訂正・取消する立替の、今の内容。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ExpenseToChange {
    pub seen: SeenExpense,
    /// 参加中の人、停止中の人の順。
    pub members: Vec<Candidate>,
    pub input: ExpenseInput,
    /// 今日（`YYYY-MM-DD`）。
    pub today: String,
    /// 定期支払いの立替か。立替日は変えられない。
    pub recurring: bool,
    /// 取り消した後の貸し借り。会計メンバーごと。
    pub cancelled: Vec<BalanceChange>,
    /// 選べる取消の理由。
    pub reasons: Vec<ReasonChoice>,
}

/// 利用者が見ている立替。確定するときに、そのまま送り返す。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SeenExpense {
    pub record: String,
    pub version: u64,
    pub settled: bool,
    pub members_version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BalanceChange {
    pub name: String,
    pub before: Amount,
    pub after: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CorrectionToPreview {
    pub record: String,
    pub input: ExpenseInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CorrectExpense {
    /// [`RegisterExpense`] と同じ、操作の ID。
    pub operation: String,
    pub seen: SeenExpense,
    pub input: ExpenseInput,
    /// 書かなくてもよい。
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CancelExpense {
    /// [`RegisterExpense`] と同じ、操作の ID。
    pub operation: String,
    pub seen: SeenExpense,
    pub reason: ReasonChoice,
    /// 理由が「その他」のときの説明。
    pub text: String,
}

/// 立替の登録・訂正・取消と、請求なしの結果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Recorded {
    pub line: Line,
    /// Discord に投稿できたか。できていなければ、あとで自動で送り直す。
    pub posted: bool,
    pub balances: Vec<Balance>,
}

/// 記録しなかった理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum NotRecorded {
    /// 入力が規則に合わない。
    Input,
    /// 見ていた間に、会計メンバーが変わった。
    MembersChanged,
    /// 見ていた間に、対象の立替か定期支払いが変わったか、立替が精算に入った。
    RecordChanged,
    /// 同じ操作で、別の内容がもう記録されている。
    AlreadyUsed,
    /// Bot に、投稿する権限が足りない。
    CannotPost,
    /// Bot が投稿できるか、確かめられなかった。
    PostingUnknown,
    /// ほかの記録と重なった。
    Busy,
}

impl NotRecorded {
    /// `error` が、確かに記録していない誤りなら、その理由。
    pub(crate) fn of(error: AppError) -> Option<Self> {
        match error {
            AppError::Expense(_)
            | AppError::Adjustment(_)
            | AppError::Change(ChangeError::Unchanged | ChangeError::InvalidReason) => {
                Some(Self::Input)
            }
            AppError::Change(ChangeError::Stale | ChangeError::Cancelled)
            | AppError::Settlement(SettlementError::ClosedChanged) => Some(Self::RecordChanged),
            AppError::Form(FormError::CandidatesChanged) => Some(Self::MembersChanged),
            AppError::Form(FormError::AlreadySubmitted) => Some(Self::AlreadyUsed),
            AppError::Bot(BotError::PermissionsRequired) => Some(Self::CannotPost),
            AppError::Bot(
                BotError::InvalidSettings
                | BotError::PermissionsRetry
                | BotError::PermissionsUnavailable,
            ) => Some(Self::PostingUnknown),
            AppError::Storage(StorageError::Conflict) => Some(Self::Busy),
            AppError::Billing(error) => Some(Self::of_billing(error)),
            AppError::IdUnavailable
            | AppError::Storage(_)
            | AppError::Draft(_)
            | AppError::Confirmation(_)
            | AppError::Form(_)
            | AppError::Settlement(_)
            | AppError::Members(_)
            | AppError::InteractionUnavailable => None,
        }
    }
}

impl ExpenseInput {
    pub(crate) fn of(form: &ExpenseForm) -> Option<Self> {
        Some(Self {
            terms: TermsInput::of(form)?,
            day: form.expense_date.clone(),
            memo: form.description.clone(),
        })
    }

    pub(crate) fn form(&self) -> ExpenseForm {
        let TermsInput {
            title,
            amount,
            payer,
            split,
            shares,
        } = &self.terms;
        let values = |read: fn(&str) -> String| -> BTreeMap<String, String> {
            shares
                .iter()
                .map(|share| (share.member.clone(), read(&share.value)))
                .collect()
        };
        ExpenseForm {
            title: title.trim().into(),
            description: self.memo.trim().into(),
            expense_date: self.day.clone(),
            amount: yen_text(amount),
            payer: payer.clone(),
            participants: shares.iter().map(|share| share.member.clone()).collect(),
            split: Some((*split).into()),
            ratios: match split {
                Split::Ratio => values(number_text),
                Split::Equal | Split::Amounts => BTreeMap::new(),
            },
            amounts: match split {
                Split::Amounts => values(yen_text),
                Split::Equal | Split::Ratio => BTreeMap::new(),
            },
        }
    }
}

impl TermsInput {
    fn of(form: &ExpenseForm) -> Option<Self> {
        let value = |member: &String| {
            let values = [&form.ratios, &form.amounts];
            values.into_iter().find_map(|values| values.get(member))
        };
        Some(Self {
            title: form.title.clone(),
            amount: form.amount.clone(),
            payer: form.payer.clone(),
            split: form.split?.into(),
            shares: form
                .participants
                .iter()
                .map(|member| ShareInput {
                    member: member.clone(),
                    value: value(member).cloned().unwrap_or_default(),
                })
                .collect(),
        })
    }
}

/// 日本語の入力のまま打たれた、全角の数字と小数点を読めるようにする。
fn number_text(text: &str) -> String {
    text.trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => u32::from(c)
                .checked_sub(u32::from('０'))
                .and_then(|digit| char::from_digit(digit, 10))
                .unwrap_or(c),
            '．' | '。' => '.',
            _other => c,
        })
        .collect()
}

/// 円の額。桁の区切りも読み飛ばす。
fn yen_text(text: &str) -> String {
    number_text(text).replace([',', '，'], "")
}

/// 参加中の人、停止中の人の順。それぞれの中では、固定IDの順のまま。
fn in_order(members: &[Member]) -> impl Iterator<Item = &Member> {
    let active = members.iter().filter(|m| m.is_active());
    active.chain(members.iter().filter(|m| !m.is_active()))
}

pub(crate) fn start(
    current: MembersVersion,
    actor: DiscordUserId,
    now: Timestamp,
) -> AppResult<NewExpense> {
    let MembersVersion { version, members } = current;
    let RecordForm::Expense(form) = RecordForm::new_expense(&members, actor).dated_today(now)
    else {
        return Err(invalid_data());
    };
    let people = People::members_only(members);
    let names = names_of(&people);
    Ok(NewExpense {
        members_version: version,
        members: candidates(&people, &names),
        input: ExpenseInput::of(&form).ok_or_else(invalid_data)?,
    })
}

/// 訂正・取消する立替 `change` の、今の内容。
pub(crate) fn to_change(
    change: &Change,
    members_version: u64,
    balances: &[BalanceRow],
    now: Timestamp,
) -> AppResult<ExpenseToChange> {
    let Preview::Expense { expense, .. } = &change.before else {
        return Err(AdjustmentError::FixedTerms.into());
    };
    let members: Vec<Member> = balances.iter().map(|row| row.member.clone()).collect();
    let people = People::members_only(members);
    let names = names_of(&people);
    let form = expense.to_form();
    let recurring = change.recurring.is_some();
    Ok(ExpenseToChange {
        seen: SeenExpense {
            record: change.record.as_str().into(),
            version: change.previous.get(),
            settled: change.settled,
            members_version,
        },
        members: candidates(&people, &names),
        input: ExpenseInput::of(&form).ok_or_else(invalid_data)?,
        today: ExpenseDate::day_of(now)
            .ok_or_else(invalid_data)?
            .to_string(),
        recurring,
        cancelled: balances
            .iter()
            .map(|row| {
                let undone = expense.terms().delta_of(row.member.id());
                BalanceChange {
                    name: names.member(&row.member),
                    before: (&row.amount).into(),
                    after: (&row.amount.minus(&undone)).into(),
                }
            })
            .collect(),
        reasons: [
            Some(ReasonChoice::Mistake),
            Some(ReasonChoice::FullRefund),
            recurring.then_some(ReasonChoice::NoCharge),
            Some(ReasonChoice::Other),
        ]
        .into_iter()
        .flatten()
        .collect(),
    })
}

/// 入力の途中の計算。`change` があれば、その立替の訂正として計算する。
pub(crate) fn preview(
    input: &ExpenseInput,
    now: &[BalanceRow],
    change: Option<&Change>,
) -> AppResult<ExpensePreview> {
    let form = input.form();
    let members: Vec<Member> = now.iter().map(|row| row.member.clone()).collect();
    let replaced = |id: &MemberId| match change.map(|c| &c.before) {
        Some(Preview::Expense { expense, .. }) => expense.terms().delta_of(id),
        Some(Preview::Adjustment { .. }) | None => ExactAmount::zero(),
    };
    let checked = match change {
        Some(change) => entry::correction(change, &form, &members),
        None => entry::preview(&form, &members),
    };
    calculation(&form, now, replaced, checked)
}

/// 打たれた内容の計算。`replaced` は、置き換える前の立替での、その人の増減。
pub(crate) fn calculation(
    form: &ExpenseForm,
    now: &[BalanceRow],
    replaced: impl Fn(&MemberId) -> ExactAmount,
    checked: AppResult<impl Sized>,
) -> AppResult<ExpensePreview> {
    let known = |id: &MemberId| now.iter().any(|row| row.member.id() == id);
    // 件名などがまだでも、額と人が決まっていれば計算を見せる。
    let terms = form
        .terms()
        .ok()
        .filter(|terms| known(terms.payer()) && terms.shares().keys().all(known));
    Ok(ExpensePreview {
        rows: terms.map(|terms| {
            now.iter()
                .map(|row| {
                    let member = row.member.id();
                    let delta = terms.delta_of(member).minus(&replaced(member));
                    PreviewRow {
                        member: member.as_str().into(),
                        share: (&terms.share_of(member)).into(),
                        before: (&row.amount).into(),
                        after: (&row.amount.plus(&delta)).into(),
                    }
                })
                .collect()
        }),
        rest: form.amounts_rest().map(|rest| Rest::of(&rest)),
        difference: None,
        problem: match checked {
            Ok(_) => None,
            Err(AppError::Expense(problem)) => Some(problem.into()),
            Err(AppError::Change(ChangeError::Unchanged)) => Some(InputProblem::Unchanged),
            Err(error) => return Err(error),
        },
    })
}

pub(crate) fn names_of(people: &People) -> Names<'_> {
    Names::new(
        people,
        people.members.iter().map(|m| (m.id(), m.name())),
        [],
    )
}

pub(crate) fn candidates(people: &People, names: &Names<'_>) -> Vec<Candidate> {
    in_order(&people.members)
        .map(|member| Candidate {
            member: member.id().as_str().into(),
            name: names.member(member),
        })
        .collect()
}

impl Rest {
    fn of(rest: &AmountsRest) -> Self {
        let over = rest.rest.as_rational() < ExactAmount::zero().as_rational();
        Self {
            amount: (&rest.rest).into(),
            last: match rest.blank.as_slice() {
                [last] if !over => Some(last.as_str().into()),
                _not_last => None,
            },
        }
    }
}

impl From<ExpenseInputError> for InputProblem {
    fn from(error: ExpenseInputError) -> Self {
        match error {
            ExpenseInputError::Title => Self::Title,
            ExpenseInputError::Description => Self::Memo,
            ExpenseInputError::ExpenseDate => Self::Day,
            ExpenseInputError::CandidatesChanged => Self::Payer,
            ExpenseInputError::Terms(error) => match error {
                TermsError::Total => Self::Amount,
                TermsError::Ratios => Self::Ratios,
                TermsError::Amounts | TermsError::Split => Self::Amounts,
                TermsError::Mismatch => Self::Mismatch,
                TermsError::Participants | TermsError::Malformed => Self::Participants,
            },
            ExpenseInputError::VariableSplit(_) => Self::Amounts,
        }
    }
}

/// 件名に `title` を含む、前の立替。取り消したものと、定期支払いのものは出さない。
pub(crate) fn past(
    overview: &Overview,
    people: &People,
    title: &str,
) -> AppResult<Vec<PastExpense>> {
    let title = title.trim();
    if title.is_empty() {
        return Ok(vec![]);
    }
    let search = Search {
        title: Some(title.into()),
        kind: Some(Kind::OtherExpense),
        ..Search::default()
    };
    let found: Vec<(_, &Record)> = overview
        .rows()
        .iter()
        .filter(|row| search.matches(row))
        .filter_map(|row| match &row.item {
            Item::Record(record) if !record.is_cancelled() => Some((row, &**record)),
            Item::Record(_) | Item::Settlement(_) | Item::Skip(_) => None,
        })
        .take(PAST_SHOWN)
        .collect();
    let shown = found
        .iter()
        .flat_map(|(_, record)| shown_in_line(&record.latest().preview));
    let names = Names::new(people, shown, []);
    found
        .iter()
        .map(|(row, record)| {
            let Preview::Expense { expense, .. } = &record.latest().preview else {
                return Err(invalid_data());
            };
            Ok(PastExpense {
                line: line(row, &names)?,
                terms: TermsInput::of(&expense.to_form()).ok_or_else(invalid_data)?,
            })
        })
        .collect()
}

impl RegisterExpense {
    /// 操作の ID が読めなければ `None`。
    pub(crate) fn submission(&self) -> Option<Submission> {
        Some(Submission {
            operation: SessionId::parse(&self.operation)?,
            members_version: self.members_version,
            action: Action::Register(self.input.form()),
        })
    }
}

impl CorrectExpense {
    pub(crate) fn submission(&self) -> Option<Submission> {
        let revision = Revision::Correct {
            form: self.input.form(),
            reason: self.reason.trim().into(),
        };
        self.seen.submission(&self.operation, revision)
    }
}

impl CancelExpense {
    pub(crate) fn submission(&self) -> Option<Submission> {
        let (reason, text) = match self.reason {
            ReasonChoice::Mistake => (ReasonPreset::Mistake, "誤登録"),
            ReasonChoice::FullRefund => (ReasonPreset::FullRefund, "全額返金"),
            ReasonChoice::NoCharge => (ReasonPreset::NoCharge, "今回は請求がなかった"),
            ReasonChoice::Other => (ReasonPreset::Other, self.text.trim()),
        };
        let revision = Revision::Cancel {
            reason,
            text: text.into(),
        };
        self.seen.submission(&self.operation, revision)
    }
}

impl SeenExpense {
    fn submission(&self, operation: &str, revision: Revision) -> Option<Submission> {
        Some(Submission {
            operation: SessionId::parse(operation)?,
            members_version: self.members_version,
            action: Action::Revise {
                seen: Seen {
                    record: RecordKey::parse(&self.record)?,
                    version: EventSeq::new(self.version)?,
                    settled: self.settled,
                },
                revision,
            },
        })
    }
}

pub(crate) fn recorded(
    overview: &Overview,
    balance_rows: &[BalanceRow],
    people: &People,
    key: &RecordKey,
) -> AppResult<Recorded> {
    let (row, record) = overview
        .rows()
        .iter()
        .find_map(|row| match &row.item {
            Item::Record(record) if record.latest().record() == key => Some((row, record)),
            Item::Record(_) | Item::Settlement(_) | Item::Skip(_) => None,
        })
        .ok_or_else(invalid_data)?;
    let shown = shown_members(balance_rows).chain(shown_in_line(&record.latest().preview));
    let names = Names::new(people, shown, []);
    Ok(Recorded {
        line: line(row, &names)?,
        posted: record
            .versions()
            .all(|version| version.receipt.delivery == Delivery::Sent),
        balances: balances(balance_rows, &names),
    })
}

/// 回を請求なしにした結果。
pub(crate) fn skipped(
    overview: &Overview,
    balance_rows: &[BalanceRow],
    people: &People,
    rule: BillingRuleNo,
    month: BillingMonth,
) -> AppResult<Recorded> {
    let skip = overview.skip(rule, month).ok_or_else(invalid_data)?;
    let row = overview
        .rows()
        .iter()
        .find(|row| matches!(&row.item, Item::Skip(one) if one == skip))
        .ok_or_else(invalid_data)?;
    let names = Names::new(
        people,
        shown_members(balance_rows),
        [Actor::Member(skip.actor)],
    );
    Ok(Recorded {
        line: line(row, &names)?,
        posted: true,
        balances: balances(balance_rows, &names),
    })
}

#[cfg(test)]
mod tests;
