mod allocation;
mod expense_date;

pub use allocation::{AllocationSpec, ExpenseTerms};
pub use expense_date::ExpenseDate;

use crate::billing::VariableSplitError;
use crate::time::Timestamp;
use crate::{ExactAmount, MemberId, PositiveYen};
use std::collections::BTreeMap;

/// 件名の上限（文字数）。
pub const TITLE_MAX_CHARS: usize = 100;
/// 説明の上限（文字数）。
pub const DESCRIPTION_MAX_CHARS: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitMethod {
    Share(ShareSplit),
    /// 一人ずつ金額を決める。
    Amounts,
}

/// 総額が未定でも決められる配分。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShareSplit {
    Equal,
    Ratio,
}

impl ShareSplit {
    pub const ALL: [Self; 2] = [Self::Equal, Self::Ratio];
}

/// 立替の入力のどこが規則に合わないか。最初に見つかった1つを返す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpenseInputError {
    /// 説明が長すぎる。
    Description,
    /// 立替日が日付として読めない。
    ExpenseDate,
    /// 件名が空か、長すぎる。
    Title,
    /// 支払った人か負担する人が、今の候補にいない。
    CandidatesChanged,
    /// 金額・人・分け方の条件が規則に合わない。
    Terms(TermsError),
    VariableSplit(VariableSplitError),
}

/// 金額・人・分け方の条件（[`ExpenseForm::terms`]）のどこが規則に合わないか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermsError {
    /// 人の ID の形が誤っている（フォームの外から来た値）。
    Malformed,
    /// 分け方が未選択。
    Split,
    /// 比率が足りないか、数として読めない。
    Ratios,
    /// 一人ずつの金額が足りないか、数として読めない。
    Amounts,
    /// 負担する人の選び方が規則に合わない（空、重複など）。
    Participants,
    /// 合計金額が正の整数でない。
    Total,
    /// 一人ずつの金額の合計が、合計金額と合わない。
    Mismatch,
}

impl From<TermsError> for ExpenseInputError {
    fn from(error: TermsError) -> Self {
        Self::Terms(error)
    }
}

impl From<VariableSplitError> for ExpenseInputError {
    fn from(error: VariableSplitError) -> Self {
        Self::VariableSplit(error)
    }
}

/// 立替のフォームに打たれたままの値（未検証の入力）。自由入力は誤った値も消さずにフォームへ戻すため、文字列で持つ。分け方は未選択も表せる。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ExpenseForm {
    pub title: String,
    pub description: String,
    /// 空なら、登録した日を立替日とする。
    pub expense_date: String,
    pub amount: String,
    pub payer: String,
    pub participants: Vec<String>,
    pub split: Option<SplitMethod>,
    pub ratios: BTreeMap<String, String>,
    pub amounts: BTreeMap<String, String>,
}

/// 総額から、一人ずつ決めた金額を引いた残り。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmountsRest {
    /// 決めた金額の合計が総額より多ければ、負になる。
    pub rest: ExactAmount,
    /// 負担する人のうち、まだ金額を決めていない人。
    pub blank: Vec<MemberId>,
}

/// 検証済みの立替。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expense {
    title: String,
    description: String,
    expense_date: Option<ExpenseDate>,
    /// 支払った人と負担する人。並びは検証のときの候補の順。
    people: Vec<MemberId>,
    /// フォームへ戻す順。候補の並びとは別に保持する。
    participants: Vec<MemberId>,
    terms: ExpenseTerms,
}

/// 一人分の負担額と、残高の増減。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpenseLine {
    member: MemberId,
    share: ExactAmount,
    delta: ExactAmount,
}

impl ExpenseLine {
    pub fn member(&self) -> &MemberId {
        &self.member
    }
    /// この立替で負担する額。
    pub fn share(&self) -> &ExactAmount {
        &self.share
    }
    /// 残高の増減（支払った額 − 負担する額）。
    pub fn delta(&self) -> &ExactAmount {
        &self.delta
    }
}

impl ExpenseForm {
    /// 件名・説明・人・金額・分け方を確かめる。`members` は今の候補。
    /// 確かめる順は、説明 → 立替日 → 件名 → 人が候補にいるか → 金額と分け方（[`ExpenseForm::terms`]）。
    pub fn validate(&self, members: &[MemberId]) -> Result<Expense, ExpenseInputError> {
        if self.description.chars().count() > DESCRIPTION_MAX_CHARS {
            return Err(ExpenseInputError::Description);
        }
        let expense_date = match self.expense_date.as_str() {
            "" => None,
            text => Some(ExpenseDate::parse(text).ok_or(ExpenseInputError::ExpenseDate)?),
        };
        if self.title.trim().is_empty() || self.title.chars().count() > TITLE_MAX_CHARS {
            return Err(ExpenseInputError::Title);
        }
        let known = |id: &str| members.iter().any(|m| m.as_str() == id);
        if !known(&self.payer) || !self.participants.iter().all(|p| known(p)) {
            return Err(ExpenseInputError::CandidatesChanged);
        }
        let (terms, participants) = self.checked_terms()?;
        let people = members
            .iter()
            .filter(|m| *m == terms.payer() || participants.contains(m))
            .cloned()
            .collect();
        Ok(Expense {
            title: self.title.clone(),
            description: self.description.clone(),
            expense_date,
            people,
            participants,
            terms,
        })
    }

    /// 設定額を持たない定期支払いの件名・人・配分だけを検証する。
    pub fn validate_recurring(
        &self,
        members: &[MemberId],
    ) -> Result<ShareSplit, ExpenseInputError> {
        let split = match self.split.ok_or(TermsError::Split)? {
            SplitMethod::Share(split) => split,
            SplitMethod::Amounts => return Err(VariableSplitError::Amounts.into()),
        };
        let mut form = self.clone();
        form.amount = "1".into();
        form.validate(members).map(|_| split)
    }

    /// 打たれた立替日を、保存する書き方にそろえる。読めなければ、直せるように打たれたまま残す。
    #[must_use]
    pub fn with_dated_input(mut self, now: Timestamp) -> Self {
        if let Some(on) = ExpenseDate::parse_input(&self.expense_date, now) {
            self.expense_date = on.to_string();
        } else if self.expense_date.trim().is_empty() {
            self.expense_date.clear();
        }
        self
    }

    /// 金額と分け方を、会計ドメインの条件にする。候補にいるかは確かめない
    /// （保存されていた記録を読み戻すときにも使うため）。
    /// 確かめる順は、負担する人の ID → 分け方 → 比率・金額 → 負担する人の選び方 → 合計金額
    /// → 支払った人の ID → 合計の一致。
    pub fn terms(&self) -> Result<ExpenseTerms, TermsError> {
        self.checked_terms().map(|(terms, _)| terms)
    }

    /// [`ExpenseForm::terms`] と、読んだ負担する人の ID（入力の順）。
    fn checked_terms(&self) -> Result<(ExpenseTerms, Vec<MemberId>), TermsError> {
        let ids: Vec<MemberId> = self
            .participants
            .iter()
            .map(|id| MemberId::parse(id))
            .collect::<Result<_, _>>()
            .map_err(|_| TermsError::Malformed)?;
        let spec = match self.split.ok_or(TermsError::Split)? {
            SplitMethod::Share(ShareSplit::Equal) => AllocationSpec::equal(ids.clone()),
            SplitMethod::Share(ShareSplit::Ratio) => AllocationSpec::ratio(Self::rows(
                &ids,
                &self.ratios,
                ExactAmount::parse_ratio_input,
                TermsError::Ratios,
            )?),
            SplitMethod::Amounts => AllocationSpec::amounts(Self::rows(
                &ids,
                &self.amounts,
                AllocationSpec::parse_amount_input,
                TermsError::Amounts,
            )?),
        }
        .map_err(|_| TermsError::Participants)?;
        let amount = PositiveYen::parse_input(&self.amount).map_err(|_| TermsError::Total)?;
        let payer = MemberId::parse(&self.payer).map_err(|_| TermsError::Malformed)?;
        let terms = ExpenseTerms::new(amount, payer, spec).map_err(|_| TermsError::Mismatch)?;
        Ok((terms, ids))
    }

    /// 一人ずつ金額を決めるときの、残りの額。ほかの分け方か、読めない値があれば `None`。
    pub fn amounts_rest(&self) -> Option<AmountsRest> {
        if self.split != Some(SplitMethod::Amounts) {
            return None;
        }
        let mut rest = ExactAmount::from_yen(&PositiveYen::parse_input(&self.amount).ok()?);
        let mut blank = vec![];
        for id in &self.participants {
            let member = MemberId::parse(id).ok()?;
            match self.amounts.get(id).map(String::as_str) {
                None | Some("") => blank.push(member),
                Some(text) => {
                    let amount = AllocationSpec::parse_amount_input(text).ok()?;
                    rest = rest.minus(&ExactAmount::from_integer(amount));
                }
            }
        }
        Some(AmountsRest { rest, blank })
    }

    /// 一人ずつの値（比率か金額）を、負担する人の順に読む。足りないか読めなければ `error`。
    fn rows<T, E>(
        ids: &[MemberId],
        values: &BTreeMap<String, String>,
        parse: impl Fn(&str) -> Result<T, E>,
        error: TermsError,
    ) -> Result<Vec<(MemberId, T)>, TermsError> {
        ids.iter()
            .map(|id| {
                let value = values.get(id.as_str()).ok_or(error)?;
                let parsed = parse(value).map_err(|_| error)?;
                Ok((id.clone(), parsed))
            })
            .collect()
    }

    /// 訂正の内容が、元の記録と同じか。金額・人・分け方の条件と、件名・説明・立替日を比べる。
    /// 条件は読んだあとの値で比べるので、比率の「1」と「1.0」は同じとみなす。
    /// どちらかの条件が読めなければ、その誤りを返す（この入力 → 元の記録の順）。
    pub fn is_unchanged_from(&self, before: &Self) -> Result<bool, TermsError> {
        let after_terms = self.terms()?;
        let before_terms = before.terms()?;
        Ok(after_terms == before_terms
            && self.title == before.title
            && self.description == before.description
            && self.expense_date == before.expense_date)
    }
}

impl Expense {
    pub fn matches_form(&self, form: &ExpenseForm) -> Result<bool, TermsError> {
        Ok(form.terms()? == self.terms
            && form.title == self.title
            && form.description == self.description
            && form.expense_date == self.expense_date_input())
    }

    /// 訂正フォームの初期値。数値は検証済みの値から正規化して作る。
    pub fn to_form(&self) -> ExpenseForm {
        let allocation = self.terms.allocation();
        let ratios = allocation.ratio_weights();
        let amounts = allocation.individual_amounts();
        ExpenseForm {
            title: self.title.clone(),
            description: self.description.clone(),
            expense_date: self.expense_date_input(),
            amount: self.terms.amount().as_integer().to_string(),
            payer: self.terms.payer().as_str().into(),
            participants: self
                .participants
                .iter()
                .map(|id| id.as_str().into())
                .collect(),
            split: Some(allocation.method()),
            ratios: ratios
                .into_iter()
                .flatten()
                .map(|(id, value)| (id.as_str().into(), value.decimal_or_fraction()))
                .collect(),
            amounts: amounts
                .into_iter()
                .flatten()
                .map(|(id, value)| (id.as_str().into(), value.to_string()))
                .collect(),
        }
    }

    fn expense_date_input(&self) -> String {
        self.expense_date
            .map(|on| on.to_string())
            .unwrap_or_default()
    }

    /// 立替日。登録する前に指定がなければ `None` で、最初に登録した日を立替日とする。
    pub fn expense_date(&self) -> Option<ExpenseDate> {
        self.expense_date
    }

    /// 立替日の指定がなければ、`date` にする。
    #[must_use]
    pub fn or_dated(mut self, date: Option<ExpenseDate>) -> Self {
        self.expense_date = self.expense_date.or(date);
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn description(&self) -> &str {
        &self.description
    }
    pub fn terms(&self) -> &ExpenseTerms {
        &self.terms
    }

    pub fn participants(&self) -> &[MemberId] {
        &self.participants
    }

    /// 支払った人と負担する人の一人ずつの額。並びは検証のときの候補の順で、ほかの人は含めない。
    /// 増減を全員分足すと 0 になる。
    pub fn lines(&self) -> Vec<ExpenseLine> {
        self.people
            .iter()
            .map(|member| ExpenseLine {
                member: member.clone(),
                share: self.terms.share_of(member),
                delta: self.terms.delta_of(member),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
