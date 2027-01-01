use super::{exact, exact_parts, invalid, member_id, millis, parse, read, time, ExpenseInputBody};
#[cfg(any(target_arch = "wasm32", test))]
use roomshare_application::ids::MessageId;
#[cfg(target_arch = "wasm32")]
use roomshare_application::ids::SessionId;
use roomshare_application::ids::{ConfirmationId, RequestKey};
use roomshare_application::ledger::LedgerEvent;
#[cfg(target_arch = "wasm32")]
use roomshare_application::post::{UnsentPost, UnsentTarget};
#[cfg(any(target_arch = "wasm32", test))]
use roomshare_application::record::delivery::PublicPost;
use roomshare_application::record::{
    self, AppResult, Change, Member, Person, Preview, ReasonInput, RecordForm, Reference,
    ReferenceTarget,
};
use roomshare_dialogue::draft::{ConfirmationStatus, DraftGuard};
use roomshare_dialogue::record::{Confirmation, Draft};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordFamily, RecordKey};
#[cfg(any(target_arch = "wasm32", test))]
use roomshare_domain::revision::EventSeq;
use roomshare_domain::revision::Revision;
use roomshare_domain::MemberId;
use serde::{Deserialize, Serialize};

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Deserialize)]
pub(super) struct PublicPostRow {
    pub(super) confirmation: String,
    pub(super) seq: u64,
    pub(super) status: String,
    pub(super) message_id: Option<String>,
    pub(super) first_tried: Option<u64>,
    pub(super) tried: Option<u64>,
}

/// 送れていない投稿。精算には `record` がない。
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(super) struct UnsentPostRow {
    record: Option<String>,
    confirmation: String,
    status: String,
    first_tried: Option<u64>,
    tried: Option<u64>,
}

#[cfg(target_arch = "wasm32")]
impl UnsentPostRow {
    pub(super) fn decode(self) -> AppResult<UnsentPost> {
        Ok(UnsentPost {
            target: match self.record {
                Some(record) => UnsentTarget::Record(read(RecordKey::parse(&record))?),
                None => UnsentTarget::Settlement(read(SessionId::parse(&self.confirmation))?),
            },
            state: super::post_state(&self.status, self.first_tried, self.tried)?,
        })
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl PublicPostRow {
    pub(super) fn decode(self) -> AppResult<PublicPost> {
        Ok(PublicPost {
            confirmation: read(ConfirmationId::restore(&self.confirmation))?,
            event_seq: read(EventSeq::new(self.seq))?,
            state: super::post_state(&self.status, self.first_tried, self.tried)?,
            message_id: self
                .message_id
                .as_deref()
                .map(|value| read(MessageId::parse(value)))
                .transpose()?,
        })
    }
}

pub fn member_no(id: &MemberId) -> AppResult<u64> {
    id.as_str()
        .strip_prefix("M-")
        .and_then(|n| n.parse().ok())
        .filter(|n| *n > 0)
        .ok_or_else(invalid)
}
pub fn member(no: u64) -> AppResult<MemberId> {
    member_id(&format!("M-{no}"))
}
pub fn family_code(f: RecordFamily) -> &'static str {
    match f {
        RecordFamily::Expense => "expense",
        RecordFamily::Adjustment => "adjustment",
    }
}
pub fn family(code: &str) -> AppResult<RecordFamily> {
    match code {
        "expense" => Ok(RecordFamily::Expense),
        "adjustment" => Ok(RecordFamily::Adjustment),
        _ => Err(invalid()),
    }
}
pub fn intent_code(i: ChangeIntent) -> &'static str {
    match i {
        ChangeIntent::Correct => "correct",
        ChangeIntent::Cancel => "cancel",
    }
}
pub fn intent(code: &str) -> AppResult<ChangeIntent> {
    match code {
        "correct" => Ok(ChangeIntent::Correct),
        "cancel" => Ok(ChangeIntent::Cancel),
        _ => Err(invalid()),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpenseRow {
    pub confirmation: String,
    pub title: String,
    pub description: String,
    pub expense_date: Option<String>,
    pub amount: String,
    pub payer: u64,
    pub payer_name: String,
    pub split: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonRow {
    pub confirmation: String,
    pub member: u64,
    pub position: u64,
    pub name: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShareRow {
    pub confirmation: String,
    pub member: u64,
    pub position: u64,
    pub name: String,
    pub weight_n: Option<String>,
    pub weight_d: Option<String>,
    pub amount: Option<String>,
    pub share_n: String,
    pub share_d: String,
}

pub fn ordered<T>(mut rows: Vec<(u64, T)>) -> AppResult<Vec<T>> {
    rows.sort_by_key(|(p, _)| *p);
    rows.into_iter()
        .enumerate()
        .map(|(i, (p, v))| {
            if u64::try_from(i).map_err(|_| invalid())? != p {
                return Err(invalid());
            }
            Ok(v)
        })
        .collect()
}

impl ExpenseRow {
    pub fn encode(id: &str, p: &Preview) -> AppResult<(Self, Vec<PersonRow>, Vec<ShareRow>)> {
        let Preview::Expense {
            expense,
            payer,
            people,
        } = p
        else {
            return Err(invalid());
        };
        let form = expense.to_form();
        let persons = people
            .iter()
            .enumerate()
            .map(|(i, p)| {
                Ok(PersonRow {
                    confirmation: id.into(),
                    member: member_no(p.id())?,
                    position: u64::try_from(i).map_err(|_| invalid())?,
                    name: p.name().as_str().to_owned(),
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let weights = expense.terms().allocation().ratio_weights();
        let amounts = expense.terms().allocation().individual_amounts();
        let shares = expense
            .participants()
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let weight = weights
                    .as_ref()
                    .and_then(|rows| rows.iter().find(|(id, _)| *id == m))
                    .map(|(_, v)| exact_parts(v));
                let amount = amounts
                    .as_ref()
                    .and_then(|rows| rows.iter().find(|(id, _)| *id == m))
                    .map(|(_, v)| v.to_string());
                let (share_n, share_d) = exact_parts(&p.share_of(m));
                Ok(ShareRow {
                    confirmation: id.into(),
                    member: member_no(m)?,
                    position: u64::try_from(i).map_err(|_| invalid())?,
                    name: read(p.name_of(m))?.into(),
                    weight_n: weight.as_ref().map(|(n, _)| n.clone()),
                    weight_d: weight.map(|(_, d)| d),
                    amount,
                    share_n,
                    share_d,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        Ok((
            Self {
                confirmation: id.into(),
                title: form.title,
                description: form.description,
                expense_date: expense.expense_date().map(|on| on.to_string()),
                amount: form.amount,
                payer: member_no(expense.terms().payer())?,
                payer_name: payer.as_str().to_owned(),
                split: crate::stored::split(expense.terms().allocation().method()).into(),
            },
            persons,
            shares,
        ))
    }
    pub fn decode(&self, people: &[PersonRow], shares: &[ShareRow]) -> AppResult<Preview> {
        let people = ordered(
            people
                .iter()
                .filter(|p| p.confirmation == self.confirmation)
                .map(|p| (p.position, p))
                .collect(),
        )?;
        let shares = ordered(
            shares
                .iter()
                .filter(|p| p.confirmation == self.confirmation)
                .map(|p| (p.position, p))
                .collect(),
        )?;
        let method = read(crate::stored::parse_split(&self.split))?;
        let mut form = ExpenseForm {
            title: self.title.clone(),
            description: self.description.clone(),
            expense_date: self.expense_date.clone().unwrap_or_default(),
            amount: self.amount.clone(),
            payer: member(self.payer)?.as_str().into(),
            split: Some(method),
            ..ExpenseForm::default()
        };
        for s in &shares {
            let id = member(s.member)?.as_str().to_owned();
            form.participants.push(id.clone());
            match method {
                SplitMethod::Share(ShareSplit::Equal) => {
                    if s.weight_n.is_some() || s.weight_d.is_some() || s.amount.is_some() {
                        return Err(invalid());
                    }
                }
                SplitMethod::Share(ShareSplit::Ratio) => {
                    if s.amount.is_some() {
                        return Err(invalid());
                    }
                    form.ratios.insert(
                        id,
                        exact(read(s.weight_n.as_deref())?, read(s.weight_d.as_deref())?)?
                            .decimal_or_fraction(),
                    );
                }
                SplitMethod::Amounts => {
                    if s.weight_n.is_some() || s.weight_d.is_some() {
                        return Err(invalid());
                    }
                    form.amounts.insert(id, read(s.amount.as_ref())?.clone());
                }
            }
        }
        let members = people
            .iter()
            .map(|p| {
                Ok(Member::new(
                    member(p.member)?,
                    super::display_name(&p.name)?,
                    None,
                    roomshare_domain::member::Participation::Active,
                ))
            })
            .collect::<AppResult<Vec<_>>>()?;
        let preview =
            record::calculate(&RecordForm::Expense(form), &members).map_err(|_| invalid())?;
        let (header, expected_people, expected_shares) =
            Self::encode(&self.confirmation, &preview)?;
        if header != *self
            || expected_people != people.into_iter().cloned().collect::<Vec<_>>()
            || expected_shares != shares.into_iter().cloned().collect::<Vec<_>>()
        {
            return Err(invalid());
        }
        Ok(preview)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdjustmentRow {
    pub confirmation: String,
    pub increase: u64,
    pub increase_name: String,
    pub decrease: u64,
    pub decrease_name: String,
    pub amount: String,
    pub reason: String,
    pub reference_seq: Option<u64>,
}
pub fn reference(seq: u64, events: &[LedgerEvent]) -> AppResult<Reference> {
    let e = read(events.iter().find(|e| e.seq().get() == seq))?;
    let target = match e.receipt() {
        Some(r) => {
            if r.change().is_some() {
                return Err(invalid());
            }
            ReferenceTarget::Record(r.family(), read(r.no())?)
        }
        None => ReferenceTarget::Settlement(read(e.settled())?.id.clone()),
    };
    Ok(Reference {
        target,
        original: e.seq(),
    })
}
impl AdjustmentRow {
    pub fn encode(id: &str, p: &Preview) -> AppResult<Self> {
        let Preview::Adjustment {
            adjustment,
            reference,
            people,
        } = p
        else {
            return Err(invalid());
        };
        let f = adjustment.to_form();
        let [increase, decrease] = people;
        Ok(Self {
            confirmation: id.into(),
            increase: member_no(increase.id())?,
            increase_name: increase.name().as_str().to_owned(),
            decrease: member_no(decrease.id())?,
            decrease_name: decrease.name().as_str().to_owned(),
            amount: f.amount,
            reason: f.reason,
            reference_seq: reference.as_ref().map(|r| r.original.get()),
        })
    }
    pub fn decode(&self, events: &[LedgerEvent]) -> AppResult<Preview> {
        let form = AdjustmentForm {
            increase: member(self.increase)?.as_str().into(),
            decrease: member(self.decrease)?.as_str().into(),
            amount: self.amount.clone(),
            reason: self.reason.clone(),
        };
        let p = Preview::Adjustment {
            adjustment: form.validate().map_err(|_| invalid())?,
            reference: self
                .reference_seq
                .map(|s| reference(s, events))
                .transpose()?,
            people: [
                Person::new(
                    member(self.increase)?,
                    super::display_name(&self.increase_name)?,
                ),
                Person::new(
                    member(self.decrease)?,
                    super::display_name(&self.decrease_name)?,
                ),
            ],
        };
        if Self::encode(&self.confirmation, &p)? != *self {
            return Err(invalid());
        }
        Ok(p)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangeRow {
    pub confirmation: String,
    pub record: String,
    pub previous_seq: u64,
    pub reason_preset: Option<String>,
    pub reason_text: String,
    #[serde(deserialize_with = "flag")]
    pub settled: bool,
}
impl ChangeRow {
    pub fn encode(id: &str, c: &Change) -> Self {
        Self {
            confirmation: id.into(),
            record: c.record.as_str().into(),
            previous_seq: c.previous.get(),
            reason_preset: c.reason.preset.map(|p| crate::stored::reason(p).into()),
            reason_text: c.reason.text.clone(),
            settled: c.settled,
        }
    }
    pub fn decode(&self, intent: ChangeIntent, events: &[LedgerEvent]) -> AppResult<Change> {
        let previous = read(events.iter().find(|e| e.seq().get() == self.previous_seq))?;
        let r = read(previous.receipt())?;
        if r.record().as_str() != self.record {
            return Err(invalid());
        }
        let original = read(events.iter().find(|e| {
            e.receipt()
                .is_some_and(|r| r.record().as_str() == self.record)
        }))?
        .seq();
        Ok(Change {
            recurring: r.recurring,
            record: read(RecordKey::parse(&self.record))?,
            no: read(r.no())?,
            original,
            previous: previous.seq(),
            before: r.preview.clone(),
            settled: self.settled,
            intent,
            reason: ReasonInput {
                preset: self
                    .reason_preset
                    .as_deref()
                    .map(|p| read(crate::stored::parse_reason(p)))
                    .transpose()?,
                text: self.reason_text.clone(),
            },
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfirmationRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_rule: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_month: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_interval: Option<u32>,
    pub id: String,
    pub actor: String,
    pub kind: String,
    pub family: String,
    pub draft_id: String,
    pub revision: u64,
    pub record_key: Option<String>,
    pub expires: u64,
    pub status: String,
}
impl ConfirmationRow {
    pub fn guard(&self) -> AppResult<DraftGuard> {
        Ok(DraftGuard::new(
            read(RequestKey::parse(&self.draft_id))?,
            read(Revision::new(self.revision))?,
        ))
    }
    pub fn decode(&self, preview: Preview, change: Option<Change>) -> AppResult<Confirmation> {
        let expected = match &change {
            Some(c) => intent_code(c.intent),
            None => "register",
        };
        if self.kind != expected || family(&self.family)? != preview.family() {
            return Err(invalid());
        }
        let status = match self.status.as_str() {
            "pending" => ConfirmationStatus::Pending,
            "failed" | "invalid" | "committed" => ConfirmationStatus::Failed,
            _ => return Err(invalid()),
        };
        let c = Confirmation::restore(
            read(ConfirmationId::restore(&self.id))?,
            self.guard()?,
            change,
            preview.into(),
            time(self.expires)?,
            status,
        );
        let recurring = match (
            self.billing_rule,
            self.billing_month.as_ref(),
            self.billing_interval,
        ) {
            (Some(rule), Some(month), Some(interval)) => Some(
                crate::billing::OccurrenceBody {
                    rule,
                    month: month.clone(),
                    interval,
                }
                .decode()?,
            ),
            (None, None, None) => None,
            (Some(_), Some(_), None)
            | (Some(_), None, Some(_) | None)
            | (None, Some(_), Some(_) | None)
            | (None, None, Some(_)) => return Err(invalid()),
        };
        let c = c.with_recurring(recurring);
        match &self.record_key {
            Some(key) => Ok(c.with_record_key(read(RecordKey::parse(key))?)),
            None => Ok(c),
        }
    }
}

// JSON に入れるのは未検証の入力と理由、参照するイベントの番号だけ。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputBody {
    pub input: ExpenseInputBody,
    pub reason_preset: Option<String>,
    pub reason_text: String,
    pub reference_seq: Option<u64>,
}
impl InputBody {
    pub fn encode(d: &Draft) -> Self {
        let mut input = ExpenseInputBody::from(d.input());
        let reference_seq = input
            .adjustment
            .as_mut()
            .and_then(|a| a.reference.take())
            .map(|r| r.original);
        Self {
            input,
            reason_preset: d
                .target()
                .and_then(|c| c.reason.preset)
                .map(|p| crate::stored::reason(p).into()),
            reason_text: d
                .target()
                .map_or_else(String::new, |c| c.reason.text.clone()),
            reference_seq,
        }
    }
    pub fn form(&self, events: &[LedgerEvent]) -> AppResult<RecordForm> {
        let mut form = self.input.decode()?;
        match &mut form {
            RecordForm::Expense(_) | RecordForm::Recurring(_, _) => {
                if self.reference_seq.is_some() {
                    return Err(invalid());
                }
            }
            RecordForm::Adjustment(a) => {
                a.reference = self
                    .reference_seq
                    .map(|s| reference(s, events))
                    .transpose()?
            }
        }
        Ok(form)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DraftRow {
    pub version: u64,
    pub draft_id: Option<String>,
    pub revision: Option<u64>,
    pub edited_at: Option<u64>,
    pub form: Option<String>,
    pub change_record: Option<String>,
    pub change_previous_seq: Option<u64>,
    pub change_intent: Option<String>,
    #[serde(deserialize_with = "optional_flag")]
    pub change_settled: Option<bool>,
    pub confirmation: Option<String>,
}
impl DraftRow {
    pub fn requires_history(&self) -> AppResult<bool> {
        Ok(self.change_record.is_some()
            || self
                .form
                .as_deref()
                .map(parse::<InputBody>)
                .transpose()?
                .is_some_and(|f| f.reference_seq.is_some()))
    }

    pub fn encode(
        version: u64,
        draft: Option<&Draft>,
        confirmation: Option<&ConfirmationId>,
    ) -> AppResult<Self> {
        let change = draft.and_then(Draft::target);
        Ok(Self {
            version,
            draft_id: draft.map(|d| d.guard().draft().as_str().into()),
            revision: draft.map(|d| d.guard().revision().get()),
            edited_at: draft.map(|d| millis(d.edited_at())).transpose()?,
            form: draft
                .map(|d| super::json(&InputBody::encode(d)))
                .transpose()?,
            change_record: change.map(|c| c.record.as_str().into()),
            change_previous_seq: change.map(|c| c.previous.get()),
            change_intent: change.map(|c| intent_code(c.intent).into()),
            change_settled: change.map(|c| c.settled),
            confirmation: confirmation.map(|c| c.as_str().into()),
        })
    }
    pub fn draft(&self, events: &[LedgerEvent]) -> AppResult<Option<Draft>> {
        let Some(id) = &self.draft_id else {
            if self.revision.is_some()
                || self.edited_at.is_some()
                || self.form.is_some()
                || self.change_record.is_some()
                || self.change_previous_seq.is_some()
                || self.change_intent.is_some()
                || self.change_settled.is_some()
            {
                return Err(invalid());
            }
            return Ok(None);
        };
        let input: InputBody = parse(read(self.form.as_deref())?)?;
        let change = match &self.change_record {
            Some(record) => Some(
                ChangeRow {
                    confirmation: String::new(),
                    record: record.clone(),
                    previous_seq: read(self.change_previous_seq)?,
                    reason_preset: input.reason_preset.clone(),
                    reason_text: input.reason_text.clone(),
                    settled: read(self.change_settled)?,
                }
                .decode(intent(read(self.change_intent.as_deref())?)?, events)?,
            ),
            None => {
                if self.change_previous_seq.is_some()
                    || self.change_intent.is_some()
                    || self.change_settled.is_some()
                    || input.reason_preset.is_some()
                    || !input.reason_text.is_empty()
                {
                    return Err(invalid());
                }
                None
            }
        };
        Ok(Some(Draft::restore(
            DraftGuard::new(
                read(RequestKey::parse(id))?,
                read(Revision::new(read(self.revision)?))?,
            ),
            input.form(events)?,
            change,
            time(read(self.edited_at)?)?,
        )))
    }
}

pub fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Bool(bool),
        Number(u8),
    }
    match Flag::deserialize(d)? {
        Flag::Bool(v) => Ok(v),
        Flag::Number(0) => Ok(false),
        Flag::Number(1) => Ok(true),
        Flag::Number(_) => Err(serde::de::Error::custom("invalid flag")),
    }
}

fn optional_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(d)?;
    match value {
        None => Ok(None),
        Some(serde_json::Value::Bool(v)) => Ok(Some(v)),
        Some(serde_json::Value::Number(n)) if n.as_u64() == Some(0) => Ok(Some(false)),
        Some(serde_json::Value::Number(n)) if n.as_u64() == Some(1) => Ok(Some(true)),
        Some(
            serde_json::Value::Number(_)
            | serde_json::Value::Null
            | serde_json::Value::String(_)
            | serde_json::Value::Array(_)
            | serde_json::Value::Object(_),
        ) => Err(serde::de::Error::custom("invalid flag")),
    }
}
