//! フォームの準備の JSON と、会計の行への変換。

use roomshare_application::error::{AppError, FormError, StorageError};
use roomshare_application::ids::{ChannelId, GuildId, RequestKey, SessionId};
#[cfg(any(target_arch = "wasm32", test))]
use roomshare_application::post::{Attempts, PostState};
use roomshare_application::record::{
    AdjustmentDraft, AppResult, Change, Delivery, Member, Person, Preview, ReasonInput, RecordForm,
    Reference, ReferenceTarget,
};
use roomshare_dialogue::draft::DraftGuard;
use roomshare_dialogue::record::{Definition, FormSession, Stage};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordFamily, RecordKey, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::{EventSeq, Revision};
use roomshare_domain::time::Timestamp;
use roomshare_domain::{ExactAmount, MemberId, SettlementId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn invalid() -> AppError {
    AppError::Storage(StorageError::InvalidData)
}

pub(crate) fn read<T>(value: Option<T>) -> AppResult<T> {
    value.ok_or_else(invalid)
}

pub(crate) fn time(ms: u64) -> AppResult<Timestamp> {
    read(Timestamp::from_unix_millis(ms))
}

/// 保存する時刻（ミリ秒）。1970 年より前は保存しない（読み戻せないため）。
pub(crate) fn millis(t: Timestamp) -> AppResult<u64> {
    read(t.as_unix_millis())
}

pub(crate) fn json<T: Serialize>(value: &T) -> AppResult<String> {
    serde_json::to_string(value).map_err(|_| invalid())
}

pub(crate) fn parse<T: for<'a> Deserialize<'a>>(body: &str) -> AppResult<T> {
    serde_json::from_str(body).map_err(|_| invalid())
}

/// 正確な額の、保存する分子と分母。
pub(crate) fn exact_parts(value: &ExactAmount) -> (String, String) {
    let v = value.as_rational();
    (v.numer().to_string(), v.denom().to_string())
}

pub(crate) fn exact(n: &str, d: &str) -> AppResult<ExactAmount> {
    crate::stored::exact(n, d).map_err(|_| invalid())
}

pub(crate) fn display_name(name: &str) -> AppResult<roomshare_domain::member::DisplayName> {
    roomshare_domain::member::DisplayName::parse(name)
        .ok()
        .filter(|n| n.as_str() == name)
        .ok_or_else(invalid)
}

pub(crate) fn member_id(id: &str) -> AppResult<MemberId> {
    MemberId::parse(id).map_err(|_| invalid())
}

/// 記録の表示の番号（`E-3`・`A-1`）の接頭辞。
fn prefix(family: RecordFamily) -> &'static str {
    match family {
        RecordFamily::Expense => "E",
        RecordFamily::Adjustment => "A",
    }
}

/// 記録の表示の番号（`E-3`・`A-1`）を書く。
pub fn record_label(family: RecordFamily, no: RecordNo) -> String {
    format!("{}-{}", prefix(family), no.get())
}

/// 記録の表示の番号（`E-3`・`A-1`）を読む。`E-03` のように、書いた形と違うものは読まない。
pub fn parse_record_label(label: &str) -> Option<(RecordFamily, RecordNo)> {
    let (family, no) = if let Some(no) = label.strip_prefix("E-") {
        (RecordFamily::Expense, no)
    } else {
        (RecordFamily::Adjustment, label.strip_prefix("A-")?)
    };
    let no = RecordNo::new(no.parse().ok()?)?;
    (record_label(family, no) == label).then_some((family, no))
}

/// フォームの準備に写した会計メンバー。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemberBody {
    pub id: String,
    pub name: String,
    pub discord_user_id: String,
    /// 記録に写した名前にはこの項目がなく、参加中として読む。
    #[serde(default = "participating")]
    pub active: bool,
}

fn participating() -> bool {
    true
}

impl From<&Member> for MemberBody {
    fn from(m: &Member) -> Self {
        Self {
            id: m.id().as_str().into(),
            name: m.name().as_str().to_owned(),
            discord_user_id: m.discord().map(|d| d.to_string()).unwrap_or_default(),
            active: m.is_active(),
        }
    }
}

impl MemberBody {
    pub fn decode(&self) -> AppResult<Member> {
        Ok(Member::new(
            member_id(&self.id)?,
            display_name(&self.name)?,
            if self.discord_user_id.is_empty() {
                None
            } else {
                Some(read(DiscordUserId::parse(&self.discord_user_id))?)
            },
            if self.active {
                roomshare_domain::member::Participation::Active
            } else {
                roomshare_domain::member::Participation::Inactive
            },
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftGuardBody {
    pub draft_id: String,
    pub revision: u64,
}

impl From<&DraftGuard> for DraftGuardBody {
    fn from(g: &DraftGuard) -> Self {
        Self {
            draft_id: g.draft().as_str().into(),
            revision: g.revision().get(),
        }
    }
}

impl DraftGuardBody {
    pub fn decode(&self) -> AppResult<DraftGuard> {
        Ok(DraftGuard::new(
            read(RequestKey::parse(&self.draft_id))?,
            read(Revision::new(self.revision))?,
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReferenceBody {
    pub id: String,
    pub original: u64,
}

impl From<&Reference> for ReferenceBody {
    fn from(r: &Reference) -> Self {
        Self {
            id: match &r.target {
                ReferenceTarget::Record(family, no) => record_label(*family, *no),
                ReferenceTarget::Settlement(id) => id.as_str().into(),
            },
            original: r.original.get(),
        }
    }
}

impl ReferenceBody {
    fn decode(&self) -> AppResult<Reference> {
        let target = if self.id.starts_with("S-") {
            ReferenceTarget::Settlement(SettlementId::parse(&self.id).map_err(|_| invalid())?)
        } else {
            let (family, no) = read(parse_record_label(&self.id))?;
            ReferenceTarget::Record(family, no)
        };
        Ok(Reference {
            target,
            original: read(EventSeq::new(self.original))?,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdjustmentInputBody {
    pub increase: String,
    pub decrease: String,
    pub reason: String,
    pub reference: Option<ReferenceBody>,
}

/// フォームに打たれたままの値。残高調整では、立替だけの項目は空で `adjustment` を持つ。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpenseInputBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<crate::billing::OccurrenceBody>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjustment: Option<AdjustmentInputBody>,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expense_date: String,
    pub title: String,
    pub amount: String,
    pub payer: String,
    pub participants: Vec<String>,
    pub split: String,
    pub ratios: BTreeMap<String, String>,
    pub amounts: BTreeMap<String, String>,
}

impl From<&RecordForm> for ExpenseInputBody {
    fn from(input: &RecordForm) -> Self {
        match input {
            RecordForm::Expense(f) | RecordForm::Recurring(_, f) => Self {
                recurring: input.recurring().map(Into::into),
                adjustment: None,
                description: f.description.clone(),
                expense_date: f.expense_date.clone(),
                title: f.title.clone(),
                amount: f.amount.clone(),
                payer: f.payer.clone(),
                participants: f.participants.clone(),
                split: f.split.map(crate::stored::split).unwrap_or_default().into(),
                ratios: f.ratios.clone(),
                amounts: f.amounts.clone(),
            },
            RecordForm::Adjustment(a) => Self {
                recurring: None,
                adjustment: Some(AdjustmentInputBody {
                    increase: a.form.increase.clone(),
                    decrease: a.form.decrease.clone(),
                    reason: a.form.reason.clone(),
                    reference: a.reference.as_ref().map(ReferenceBody::from),
                }),
                description: String::new(),
                expense_date: String::new(),
                title: String::new(),
                amount: a.form.amount.clone(),
                payer: String::new(),
                participants: vec![],
                split: crate::stored::split(SplitMethod::Share(ShareSplit::Equal)).into(),
                ratios: BTreeMap::new(),
                amounts: BTreeMap::new(),
            },
        }
    }
}

impl ExpenseInputBody {
    pub fn decode(&self) -> AppResult<RecordForm> {
        let Some(a) = &self.adjustment else {
            let form = ExpenseForm {
                title: self.title.clone(),
                description: self.description.clone(),
                expense_date: self.expense_date.clone(),
                amount: self.amount.clone(),
                payer: self.payer.clone(),
                participants: self.participants.clone(),
                split: if self.split.is_empty() {
                    None
                } else {
                    Some(read(crate::stored::parse_split(&self.split))?)
                },
                ratios: self.ratios.clone(),
                amounts: self.amounts.clone(),
            };
            return Ok(match &self.recurring {
                Some(o) => RecordForm::Recurring(o.decode()?, form),
                None => RecordForm::Expense(form),
            });
        };
        // 立替だけの項目が入っていたら、どちらの記録か曖昧なので読まない。
        if self.recurring.is_some()
            || !self.title.is_empty()
            || !self.description.is_empty()
            || !self.expense_date.is_empty()
            || !self.payer.is_empty()
            || !self.participants.is_empty()
            || self.split != crate::stored::split(SplitMethod::Share(ShareSplit::Equal))
            || !self.ratios.is_empty()
            || !self.amounts.is_empty()
        {
            return Err(invalid());
        }
        Ok(RecordForm::Adjustment(AdjustmentDraft {
            form: AdjustmentForm {
                increase: a.increase.clone(),
                decrease: a.decrease.clone(),
                amount: self.amount.clone(),
                reason: a.reason.clone(),
            },
            reference: a
                .reference
                .as_ref()
                .map(ReferenceBody::decode)
                .transpose()?,
        }))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonBody {
    pub id: String,
    pub name: String,
}

/// 一人分の、正確な負担額と残高の増減。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExactPersonBody {
    pub id: String,
    pub share_n: String,
    pub share_d: String,
    pub delta_n: String,
    pub delta_d: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreviewBody {
    pub exact: Vec<ExactPersonBody>,
    pub input: ExpenseInputBody,
    pub payer_name: String,
    pub people: Vec<PersonBody>,
}

impl TryFrom<&Preview> for PreviewBody {
    type Error = AppError;

    fn try_from(p: &Preview) -> AppResult<Self> {
        let line = |person: &Person, share: &ExactAmount, delta: &ExactAmount| {
            let (share_n, share_d) = exact_parts(share);
            let (delta_n, delta_d) = exact_parts(delta);
            (
                ExactPersonBody {
                    id: person.id().as_str().into(),
                    share_n,
                    share_d,
                    delta_n,
                    delta_d,
                },
                PersonBody {
                    id: person.id().as_str().into(),
                    name: person.name().as_str().to_owned(),
                },
            )
        };
        let (rows, payer_name): (Vec<_>, String) = match p {
            Preview::Expense { payer, .. } => (
                p.expense_lines()?
                    .iter()
                    .map(|l| line(&l.person, &l.share, &l.delta))
                    .collect(),
                payer.as_str().to_owned(),
            ),
            Preview::Adjustment { .. } => (
                p.adjustment_lines()?
                    .iter()
                    .map(|l| line(&l.person, &ExactAmount::zero(), &l.delta))
                    .collect(),
                String::new(),
            ),
        };
        let (exact, people) = rows.into_iter().unzip();
        Ok(Self {
            exact,
            input: ExpenseInputBody::from(&p.input()),
            payer_name,
            people,
        })
    }
}

impl PreviewBody {
    pub fn decode(&self) -> AppResult<Preview> {
        if self.exact.len() != self.people.len() {
            return Err(invalid());
        }
        let rows = self
            .exact
            .iter()
            .zip(&self.people)
            .map(|(e, p)| {
                if e.id != p.id {
                    return Err(invalid());
                }
                Ok((
                    Person::new(member_id(&e.id)?, display_name(&p.name)?),
                    exact(&e.share_n, &e.share_d)?,
                    exact(&e.delta_n, &e.delta_d)?,
                ))
            })
            .collect::<AppResult<Vec<_>>>()?;
        if rows
            .iter()
            .map(|(person, _, _)| person.id())
            .collect::<BTreeSet<_>>()
            .len()
            != rows.len()
        {
            return Err(invalid());
        }
        let members = rows
            .iter()
            .map(|(person, _, _)| person.as_member())
            .collect::<Vec<_>>();
        let preview = roomshare_application::record::calculate(&self.input.decode()?, &members)
            .map_err(|_| invalid())?;
        let expected_payer = match &preview {
            Preview::Expense { payer, .. } => payer.as_str(),
            Preview::Adjustment { .. } => "",
        };
        let expected = preview
            .deltas()
            .into_iter()
            .map(|(id, delta)| {
                let share = preview.share_of(&id);
                (id, share, delta)
            })
            .collect::<Vec<_>>();
        let stored = rows
            .into_iter()
            .map(|(person, share, delta)| (person.id().clone(), share, delta))
            .collect::<Vec<_>>();
        if self.payer_name != expected_payer || stored != expected {
            return Err(invalid());
        }
        Ok(preview)
    }
}

/// 訂正・取消の対象。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangeBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<crate::billing::OccurrenceBody>,
    #[serde(default)]
    pub settled: bool,
    /// 記録の内部の名前。表示の番号（E-n・A-n）とは別。
    pub record_id: String,
    /// 記録の表示の番号（E-n・A-n）。
    pub id: String,
    pub original: u64,
    pub previous: u64,
    pub before: PreviewBody,
    pub cancel: bool,
    pub reason_id: Option<String>,
    pub reason: String,
}

impl TryFrom<&Change> for ChangeBody {
    type Error = AppError;

    fn try_from(c: &Change) -> AppResult<Self> {
        Ok(Self {
            recurring: c.recurring.map(Into::into),
            settled: c.settled,
            record_id: c.record.as_str().into(),
            id: record_label(c.family(), c.no),
            original: c.original.get(),
            previous: c.previous.get(),
            before: PreviewBody::try_from(&c.before)?,
            cancel: match c.intent {
                ChangeIntent::Cancel => true,
                ChangeIntent::Correct => false,
            },
            reason_id: c.reason.preset.map(|p| crate::stored::reason(p).into()),
            reason: c.reason.text.clone(),
        })
    }
}

impl ChangeBody {
    pub fn decode(&self) -> AppResult<Change> {
        let before = self.before.decode()?;
        let (family, no) = read(parse_record_label(&self.id))?;
        if family != before.family() {
            return Err(invalid());
        }
        Ok(Change {
            recurring: self.recurring.as_ref().map(|r| r.decode()).transpose()?,
            record: read(RecordKey::parse(&self.record_id))?,
            no,
            original: read(EventSeq::new(self.original))?,
            previous: read(EventSeq::new(self.previous))?,
            before,
            settled: self.settled,
            intent: if self.cancel {
                ChangeIntent::Cancel
            } else {
                ChangeIntent::Correct
            },
            reason: ReasonInput {
                preset: self
                    .reason_id
                    .as_deref()
                    .map(|code| read(crate::stored::parse_reason(code)))
                    .transpose()?,
                text: self.reason.clone(),
            },
        })
    }
}

fn change_body(change: Option<&Change>) -> AppResult<Option<ChangeBody>> {
    change.map(ChangeBody::try_from).transpose()
}

fn decode_change(change: Option<&ChangeBody>) -> AppResult<Option<Change>> {
    change.map(ChangeBody::decode).transpose()
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn post_outcome_fields(
    outcome: roomshare_application::record::delivery::PostOutcome,
) -> (&'static str, Option<String>) {
    use roomshare_application::record::delivery::PostOutcome;
    match outcome {
        PostOutcome::Sent { message_id } => ("sent", message_id.map(|id| id.to_string())),
        PostOutcome::Failed => ("failed", None),
    }
}

/// 投稿の状態と、送ろうとした時刻を読む。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn post_state(
    status: &str,
    first_tried: Option<u64>,
    tried: Option<u64>,
) -> AppResult<PostState> {
    let attempts = match (first_tried, tried) {
        (Some(first), Some(last)) => Some(Attempts {
            first: time(first)?,
            last: time(last)?,
        }),
        (None, None) => None,
        (Some(_), None) | (None, Some(_)) => return Err(invalid()),
    };
    Ok(PostState {
        delivery: delivery(status)?,
        attempts,
    })
}

/// 公開投稿の状態を読む。
pub fn delivery(code: &str) -> AppResult<Delivery> {
    match code {
        "pending" => Ok(Delivery::Pending),
        "sending" => Ok(Delivery::Sending),
        "sent" => Ok(Delivery::Sent),
        "failed" => Ok(Delivery::Failed),
        _ => Err(invalid()),
    }
}

fn stage_code(s: Stage) -> &'static str {
    match s {
        Stage::Basic => "basic",
        Stage::Conditions => "conditions",
        Stage::Ratio => "ratio",
        Stage::Amounts => "amounts",
        Stage::Details => "details",
        Stage::Reason => "reason",
        Stage::CancelOther => "cancel_other",
        Stage::Replace => "replace",
    }
}

fn stage(code: &str) -> Option<Stage> {
    Some(match code {
        "basic" => Stage::Basic,
        "conditions" => Stage::Conditions,
        "ratio" => Stage::Ratio,
        "amounts" => Stage::Amounts,
        "details" => Stage::Details,
        "reason" => Stage::Reason,
        "cancel_other" => Stage::CancelOther,
        "replace" => Stage::Replace,
        _ => return None,
    })
}

/// 入力フォームの準備（`accounting_form_sessions.body`）。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SessionBody {
    #[serde(default)]
    change: Option<ChangeBody>,
    id: String,
    guild: String,
    actor: String,
    channel: String,
    expires: u64,
    definition: u8,
    guard: Option<DraftGuardBody>,
    members: Vec<MemberBody>,
    input: ExpenseInputBody,
    stage: String,
    #[serde(default = "m1_splits")]
    allowed_splits: Vec<String>,
}

fn m1_splits() -> Vec<String> {
    vec![crate::stored::split(SplitMethod::Share(ShareSplit::Equal)).into()]
}

pub fn session_json(s: &FormSession) -> AppResult<String> {
    json(&SessionBody {
        change: change_body(s.change.as_ref())?,
        id: s.id.as_str().into(),
        guild: s.guild.to_string(),
        actor: s.actor.to_string(),
        channel: s.channel.to_string(),
        expires: millis(s.expires)?,
        definition: match s.definition {
            Definition::V1 => 1,
            Definition::V2 => 2,
        },
        guard: s.guard.as_ref().map(DraftGuardBody::from),
        members: s.members.iter().map(MemberBody::from).collect(),
        input: ExpenseInputBody::from(&s.input),
        stage: stage_code(s.stage).into(),
        allowed_splits: s
            .allowed_splits
            .iter()
            .map(|m| crate::stored::split(*m).into())
            .collect(),
    })
}

/// 入力フォームの準備を読む。`guild` と `actor` の準備でなければ使えない。
/// 読めない形なら `UnsupportedVersion`、ほかの人の準備や知らない段なら `SessionUnavailable`。
pub fn session_from_json(
    body: &str,
    guild: GuildId,
    actor: DiscordUserId,
) -> AppResult<FormSession> {
    let unsupported = || AppError::Form(FormError::UnsupportedVersion);
    let s: SessionBody = serde_json::from_str(body).map_err(|_| unsupported())?;
    let definition = match s.definition {
        1 => Some(Definition::V1),
        2 => Some(Definition::V2),
        _ => None,
    };
    let (Some(definition), Some(stage)) = (definition, stage(&s.stage)) else {
        return Err(AppError::Form(FormError::SessionUnavailable));
    };
    if s.guild != guild.to_string() || s.actor != actor.to_string() {
        return Err(AppError::Form(FormError::SessionUnavailable));
    }
    let typed = || -> AppResult<FormSession> {
        Ok(FormSession {
            id: read(SessionId::parse(&s.id))?,
            guild,
            actor,
            channel: read(ChannelId::parse(&s.channel))?,
            expires: time(s.expires)?,
            definition,
            guard: s.guard.as_ref().map(DraftGuardBody::decode).transpose()?,
            members: s
                .members
                .iter()
                .map(MemberBody::decode)
                .collect::<AppResult<_>>()?,
            input: s.input.decode()?,
            stage,
            allowed_splits: s
                .allowed_splits
                .iter()
                .map(|code| read(crate::stored::parse_split(code)))
                .collect::<AppResult<_>>()?,
            change: decode_change(s.change.as_ref())?,
        })
    };
    typed().map_err(|_| unsupported())
}

#[cfg(target_arch = "wasm32")]
pub mod d1;

pub mod tables;

#[cfg(test)]
mod tests;

#[cfg(feature = "test-support")]
pub mod fixtures;
