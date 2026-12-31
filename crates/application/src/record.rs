//! 立替と残高調整の記録。下書き・確認・受領の中身と、それを作る規則。
//!
//! 立替も残高調整も、同じ下書きの流れ（[`crate::draft`]）を通る。一人の利用者は、
//! どちらか一つの下書きを持つ。
//! 金額の表示（「1,234 1/3円」など）は表示層が作る。ここの値は表示用の文字列を持たない。

use crate::draft::{
    self, ConfirmationId, Confirming, DraftGuard, PrepareError, RequestKey, Target,
};
use crate::error::{AdjustmentError, AppError, ChangeError, DraftError, StorageError};
use crate::ids::{ChannelId, GuildId, SessionId};
use roomshare_domain::adjustment::{Adjustment, AdjustmentForm};
use roomshare_domain::change::{After, ChangeIntent, ChangeReason, ReasonPreset};
use roomshare_domain::expense::{Expense, ExpenseDate, ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordFamily, RecordKey, RecordNo, RecordStep};
use roomshare_domain::member::{DiscordUserId, DisplayName, Participation};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{ExactAmount, MemberId, SettlementId};

pub type AppResult<T> = Result<T, AppError>;

/// 記録に写した名前は、記録したときのまま残る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    id: MemberId,
    name: DisplayName,
    discord: Option<DiscordUserId>,
    participation: Participation,
}

impl Member {
    pub fn new(
        id: MemberId,
        name: DisplayName,
        discord: Option<DiscordUserId>,
        participation: Participation,
    ) -> Self {
        Self {
            id,
            name,
            discord,
            participation,
        }
    }

    pub fn id(&self) -> &MemberId {
        &self.id
    }

    pub fn name(&self) -> &DisplayName {
        &self.name
    }

    pub fn discord(&self) -> Option<DiscordUserId> {
        self.discord
    }

    pub fn participation(&self) -> Participation {
        self.participation
    }

    pub fn is_active(&self) -> bool {
        self.participation == Participation::Active
    }
}

/// 名前は確認を出したときのまま残る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    id: MemberId,
    name: DisplayName,
}

impl Person {
    pub fn new(id: MemberId, name: DisplayName) -> Self {
        Self { id, name }
    }

    pub fn id(&self) -> &MemberId {
        &self.id
    }

    pub fn name(&self) -> &DisplayName {
        &self.name
    }

    /// 記録に写した人は Discord のユーザーを持たず、参加中として扱う。
    pub fn as_member(&self) -> Member {
        Member::new(
            self.id.clone(),
            self.name.clone(),
            None,
            Participation::Active,
        )
    }
}

/// 残高調整が参照する記録（任意）。参照は表示とつながりの確認にだけ使う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub target: ReferenceTarget,
    /// 参照先の最初のイベント（記録の登録、または精算の確定）。
    pub original: EventSeq,
}

/// 参照先が、どの記録か。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceTarget {
    /// 立替（E-n）か残高調整（A-n）。
    Record(RecordFamily, RecordNo),
    /// 精算（S-n）。
    Settlement(SettlementId),
}

/// 残高調整の入力（未検証）。訂正しても、参照は変えられない。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AdjustmentDraft {
    pub form: AdjustmentForm,
    pub reference: Option<Reference>,
}

/// 下書きの入力（未検証）。自由入力は、誤った値も消さずにフォームへ戻すため、打たれたままの文字で持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordForm {
    Expense(ExpenseForm),
    Recurring(roomshare_domain::billing::BillingOccurrence, ExpenseForm),
    Adjustment(AdjustmentDraft),
}

impl RecordForm {
    pub fn recurring(&self) -> Option<roomshare_domain::billing::BillingOccurrence> {
        match self {
            Self::Recurring(o, _) => Some(*o),
            Self::Expense(_) | Self::Adjustment(_) => None,
        }
    }

    pub fn with_expense(&self, form: ExpenseForm) -> Self {
        match self.recurring() {
            Some(o) => Self::Recurring(o, form),
            None => Self::Expense(form),
        }
    }
    /// 打たれた立替日を、`now` の日をもとに読む。
    #[must_use]
    pub fn with_dated_input(self, now: Timestamp) -> Self {
        match self {
            Self::Expense(form) => Self::Expense(form.with_dated_input(now)),
            Self::Recurring(_, _) | Self::Adjustment(_) => self,
        }
    }

    /// 立替日の初期値を、`now` の日にする。定期支払いは登録した日に決まるので、入れない。
    #[must_use]
    pub fn dated_today(self, now: Timestamp) -> Self {
        match self {
            Self::Expense(form) => Self::Expense(ExpenseForm {
                expense_date: ExpenseDate::day_of(now)
                    .map(|on| on.to_string())
                    .unwrap_or_default(),
                ..form
            }),
            Self::Recurring(_, _) | Self::Adjustment(_) => self,
        }
    }

    /// 確認を出す内容にする。立替日が空なら、訂正では元の立替日、新しい立替では `now` の日にする。
    fn for_confirmation(&self, change: Option<&Change>, now: Timestamp) -> Self {
        let date = match (change, self) {
            (Some(ch), _) => ch.before.expense_date(),
            (None, Self::Expense(_)) => ExpenseDate::day_of(now),
            (None, Self::Recurring(_, _) | Self::Adjustment(_)) => None,
        };
        let mut input = self.clone();
        match &mut input {
            Self::Expense(form) | Self::Recurring(_, form) if form.expense_date.is_empty() => {
                form.expense_date = date.map(|on| on.to_string()).unwrap_or_default();
            }
            Self::Expense(_) | Self::Recurring(_, _) | Self::Adjustment(_) => {}
        }
        input
    }

    /// 新しい立替の入力の初期値。支払った人は参加中の操作者、負担する人は参加中の全員。
    pub fn new_expense(members: &[Member], actor: DiscordUserId) -> Self {
        Self::Expense(ExpenseForm {
            payer: members
                .iter()
                .find(|m| m.is_active() && m.discord == Some(actor))
                .map(|m| m.id.as_str().into())
                .unwrap_or_default(),
            participants: members
                .iter()
                .filter(|m| m.is_active())
                .map(|m| m.id.as_str().into())
                .collect(),
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        })
    }

    /// 新しい残高調整の入力（空）。
    pub fn new_adjustment(reference: Option<Reference>) -> Self {
        Self::Adjustment(AdjustmentDraft {
            form: AdjustmentForm::default(),
            reference,
        })
    }

    /// 立替か、残高調整か。
    pub fn family(&self) -> RecordFamily {
        match self {
            Self::Expense(_) | Self::Recurring(_, _) => RecordFamily::Expense,
            Self::Adjustment(_) => RecordFamily::Adjustment,
        }
    }

    /// 選ばれている分け方。残高調整は均等として扱う（分け方を持たない）。未選択なら `None`。
    pub fn split(&self) -> Option<SplitMethod> {
        match self {
            Self::Expense(form) | Self::Recurring(_, form) => form.split,
            Self::Adjustment(_) => Some(SplitMethod::Share(ShareSplit::Equal)),
        }
    }

    /// 数値の段。比率か金額で分ける立替で、負担する人がいれば、その数値を打つ段。ほかは基本の段。
    pub fn numbers_stage(&self) -> Stage {
        match self {
            Self::Expense(f) | Self::Recurring(_, f) if !f.participants.is_empty() => match f.split
            {
                Some(SplitMethod::Share(ShareSplit::Ratio)) => Stage::Ratio,
                Some(SplitMethod::Amounts) => Stage::Amounts,
                Some(SplitMethod::Share(ShareSplit::Equal)) | None => Stage::Basic,
            },
            Self::Expense(_) | Self::Recurring(_, _) | Self::Adjustment(_) => Stage::Basic,
        }
    }
}

/// 立替の、一人分の負担額と残高の増減。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub person: Person,
    pub share: ExactAmount,
    pub delta: ExactAmount,
}

/// 残高調整の、一人分の残高の増減。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect {
    pub person: Person,
    pub delta: ExactAmount,
}

/// 確認の内容。確定すると、この内容のまま記録になる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
    Expense {
        expense: Expense,
        /// 支払った人の名前。
        payer: DisplayName,
        /// 支払った人と負担する人。並びは候補の順。
        people: Vec<Person>,
    },
    Adjustment {
        adjustment: Adjustment,
        reference: Option<Reference>,
        /// 増やす人、減らす人の順。
        people: [Person; 2],
    },
}

impl Preview {
    /// 立替日。残高調整にはない。
    pub fn expense_date(&self) -> Option<ExpenseDate> {
        match self {
            Self::Expense { expense, .. } => expense.expense_date(),
            Self::Adjustment { .. } => None,
        }
    }

    /// 立替日の指定がない立替なら、`date` にする。
    #[must_use]
    pub fn or_dated(self, date: Option<ExpenseDate>) -> Self {
        match self {
            Self::Expense {
                expense,
                payer,
                people,
            } => Self::Expense {
                expense: expense.or_dated(date),
                payer,
                people,
            },
            Self::Adjustment { .. } => self,
        }
    }

    pub fn family(&self) -> RecordFamily {
        match self {
            Self::Expense { .. } => RecordFamily::Expense,
            Self::Adjustment { .. } => RecordFamily::Adjustment,
        }
    }

    /// 訂正フォームの初期値。数値は検証済みの値から正規化して作る。
    pub fn input(&self) -> RecordForm {
        match self {
            Self::Expense { expense, .. } => RecordForm::Expense(expense.to_form()),
            Self::Adjustment {
                adjustment,
                reference,
                ..
            } => RecordForm::Adjustment(AdjustmentDraft {
                form: adjustment.to_form(),
                reference: reference.clone(),
            }),
        }
    }

    /// 写した人。並びは内容の順。
    pub fn people(&self) -> Vec<&Person> {
        match self {
            Self::Expense { people, .. } => people.iter().collect(),
            Self::Adjustment { people, .. } => people.iter().collect(),
        }
    }

    /// 明細に対応する名前がなければ `StorageError::InvalidData` を返す。
    pub fn expense_lines(&self) -> AppResult<Vec<Share>> {
        match self {
            Self::Expense { expense, .. } => expense
                .lines()
                .into_iter()
                .map(|line| {
                    Ok(Share {
                        person: self
                            .people()
                            .into_iter()
                            .find(|p| p.id() == line.member())
                            .ok_or(StorageError::InvalidData)?
                            .clone(),
                        share: line.share().clone(),
                        delta: line.delta().clone(),
                    })
                })
                .collect(),
            Self::Adjustment { .. } => Ok(vec![]),
        }
    }

    /// 明細に対応する名前がなければ `StorageError::InvalidData` を返す。
    pub fn adjustment_lines(&self) -> AppResult<Vec<Effect>> {
        match self {
            Self::Adjustment { adjustment, .. } => adjustment
                .lines()
                .into_iter()
                .map(|line| {
                    Ok(Effect {
                        person: self
                            .people()
                            .into_iter()
                            .find(|p| p.id() == line.member())
                            .ok_or(StorageError::InvalidData)?
                            .clone(),
                        delta: line.delta().clone(),
                    })
                })
                .collect(),
            Self::Expense { .. } => Ok(vec![]),
        }
    }

    /// 一人ずつの残高の増減。並びは内容の順。
    pub fn deltas(&self) -> Vec<(MemberId, ExactAmount)> {
        match self {
            Self::Expense { expense, .. } => expense
                .lines()
                .into_iter()
                .map(|l| (l.member().clone(), l.delta().clone()))
                .collect(),
            Self::Adjustment { adjustment, .. } => adjustment
                .lines()
                .into_iter()
                .map(|l| (l.member().clone(), l.delta().clone()))
                .collect(),
        }
    }

    /// `id` の人の負担額。負担しない人と、残高調整では 0。
    pub fn share_of(&self, id: &MemberId) -> ExactAmount {
        match self {
            Self::Expense { expense, .. } => expense
                .terms()
                .shares()
                .get(id)
                .cloned()
                .unwrap_or_else(ExactAmount::zero),
            Self::Adjustment { .. } => ExactAmount::zero(),
        }
    }

    /// `id` の人の、写した名前。
    pub fn name_of(&self, id: &MemberId) -> Option<&str> {
        self.people()
            .into_iter()
            .find(|p| &p.id == id)
            .map(|p| p.name.as_str())
    }
}

/// 訂正・取消の理由（未検証）。確認を出すとき（[`validate_reason`]）に確かめる。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ReasonInput {
    /// 選んだ選択肢。訂正では選ばない。
    pub preset: Option<ReasonPreset>,
    pub text: String,
}

/// 訂正・取消の対象。対象を選んだときの元の記録を写す。
/// 元の記録がそのあと変わったかは、確定のときに保存先が確かめる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub recurring: Option<roomshare_domain::billing::BillingOccurrence>,
    /// 元の記録（表示の番号とは別の、内部の名前）。
    pub record: RecordKey,
    /// 元の記録の番号（E-n・A-n の n）。立替か残高調整かは `before` が決める。
    pub no: RecordNo,
    /// 元の記録の登録のイベント。
    pub original: EventSeq,
    /// 元の記録の今の版のイベント。
    pub previous: EventSeq,
    /// 元の記録の今の版の内容。
    pub before: Preview,
    /// 元の記録が精算済みか（精算済みの記録の訂正には注意書きを出す）。
    pub settled: bool,
    pub intent: ChangeIntent,
    pub reason: ReasonInput,
}

impl Change {
    pub fn family(&self) -> RecordFamily {
        self.before.family()
    }
}

impl Target for Change {
    fn intent(&self) -> ChangeIntent {
        self.intent
    }
}

/// 一人ずつの残高の増減。
pub type Deltas = Vec<(MemberId, ExactAmount)>;

/// 受領が、記録に何をしたか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReceiptKind {
    /// 新しい記録を登録した。番号は保存したときに振られる（それまでは `None`）。
    Registered {
        record: RecordKey,
        no: Option<RecordNo>,
    },
    /// 記録を訂正したか、取り消した。`delta` は残高の変わり方（訂正後 − 訂正前、取消なら − 訂正前）。
    Changed { target: Box<Change>, delta: Deltas },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Pending,
    /// 送っている途中か、送れたか分からない。
    Sending,
    Sent,
    Failed,
}

/// 受領。確定した記録の中身。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub recurring: Option<roomshare_domain::billing::BillingOccurrence>,
    pub kind: ReceiptKind,
    pub confirmation: ConfirmationId,
    pub guard: Option<DraftGuard>,
    pub preview: Preview,
    pub at: Timestamp,
    pub delivery: Delivery,
}

impl Receipt {
    /// 記録の内部の名前。
    pub fn record(&self) -> &RecordKey {
        match &self.kind {
            ReceiptKind::Registered { record, .. } => record,
            ReceiptKind::Changed { target, .. } => &target.record,
        }
    }

    /// 記録の番号。まだ振られていなければ `None`。
    pub fn no(&self) -> Option<RecordNo> {
        match &self.kind {
            ReceiptKind::Registered { no, .. } => *no,
            ReceiptKind::Changed { target, .. } => Some(target.no),
        }
    }

    /// 訂正・取消なら、その対象。
    pub fn change(&self) -> Option<&Change> {
        match &self.kind {
            ReceiptKind::Registered { .. } => None,
            ReceiptKind::Changed { target, .. } => Some(target),
        }
    }

    pub fn family(&self) -> RecordFamily {
        self.preview.family()
    }

    /// 記録に起きたこと（登録・訂正・取消）。
    pub fn step(&self) -> RecordStep {
        step_of(self.change())
    }
}

/// 訂正・取消の対象の有無から、記録に起きたことを決める。
pub fn step_of(change: Option<&Change>) -> RecordStep {
    match change.map(|c| c.intent) {
        None => RecordStep::Registered,
        Some(ChangeIntent::Correct) => RecordStep::Corrected,
        Some(ChangeIntent::Cancel) => RecordStep::Cancelled,
    }
}

/// 入力フォームの段（どの項目を出すか）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// 件名・金額・人・分け方。残高調整では、人・金額・理由。
    /// 定期支払いの回では、金額だけ（最初に入れた画面と同じ）。
    Basic,
    /// 定期支払いの回で、その回だけ変える件名・人・分け方。
    Conditions,
    Ratio,
    /// 一人ずつの金額。
    Amounts,
    Details,
    /// 訂正の理由。
    Reason,
    /// 取消の理由（選択肢「その他」の本文）。
    CancelOther,
    /// 下書きの置き換え（フォームは出さない。置き換える内容を覚えるだけ）。
    Replace,
}

/// 入力フォームの定義の版。`V1` は、分け方が均等だけのフォーム。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Definition {
    V1,
    V2,
}

/// 入力フォームの準備。フォームを開いたときに、この内容で出す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormSession {
    pub id: SessionId,
    pub guild: GuildId,
    pub actor: DiscordUserId,
    /// 準備した画面のチャンネル。ほかのチャンネルからは開けない。
    pub channel: ChannelId,
    pub expires: Timestamp,
    pub definition: Definition,
    /// 続きを書く下書きの版。新しく始めるなら `None`。
    pub guard: Option<DraftGuard>,
    /// 準備したときの候補。
    pub members: Vec<Member>,
    pub input: RecordForm,
    pub stage: Stage,
    /// 選べる分け方。
    pub allowed_splits: Vec<SplitMethod>,
    pub change: Option<Change>,
}

impl FormSession {
    /// 立替日を選べるか。定期支払いは対象月と紛らわしいので、訂正でも選べない。
    pub fn selects_expense_date(&self) -> bool {
        match &self.input {
            RecordForm::Expense(_) => self.change.as_ref().is_none_or(|c| c.recurring.is_none()),
            RecordForm::Recurring(_, _) | RecordForm::Adjustment(_) => false,
        }
    }
}

/// 下書き（入力と、訂正・取消の対象）。
pub type Draft = draft::Draft<RecordForm, Change>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationContent {
    preview: Preview,
    record_key: Option<RecordKey>,
    recurring: Option<roomshare_domain::billing::BillingOccurrence>,
}

impl From<Preview> for ConfirmationContent {
    fn from(preview: Preview) -> Self {
        Self {
            preview,
            record_key: None,
            recurring: None,
        }
    }
}

pub type Confirmation = draft::Confirmation<Change, ConfirmationContent>;
impl Confirmation {
    pub fn recurring(&self) -> Option<roomshare_domain::billing::BillingOccurrence> {
        self.target()
            .and_then(|t| t.recurring)
            .or(self.content().recurring)
    }

    pub fn with_recurring(
        mut self,
        o: Option<roomshare_domain::billing::BillingOccurrence>,
    ) -> Self {
        self.preview.recurring = o;
        self
    }

    pub fn preview(&self) -> &Preview {
        &self.content().preview
    }

    /// 確認を出した時刻。
    pub fn prepared_at(&self) -> Option<Timestamp> {
        self.expires().checked_sub(draft::CONFIRMATION_LIFETIME)
    }

    pub fn record_key(&self) -> Option<&RecordKey> {
        self.target()
            .map(|c| &c.record)
            .or(self.content().record_key.as_ref())
    }

    pub fn with_record_key(mut self, key: RecordKey) -> Self {
        self.preview.record_key = Some(key);
        self
    }
}

/// 一人分の下書き・確認・受領（保存層が読み戻す形）。
pub type Workspace = draft::Workspace<RecordForm, Change, ConfirmationContent, Receipt>;

/// 一人分の下書き・確認・受領。操作は [`crate::draft`] の規則に、記録の中身の規則を足して行う。
/// 失敗した操作は何も変えない。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Drafts(Workspace);

impl From<Workspace> for Drafts {
    fn from(workspace: Workspace) -> Self {
        Self(workspace)
    }
}

impl Drafts {
    /// 保存層が書き出すための、中身。
    pub fn workspace(&self) -> &Workspace {
        &self.0
    }

    /// `now` に使える下書き。
    pub fn current(&self, now: Timestamp) -> Option<&Draft> {
        self.0.current(now)
    }

    /// 今の確認の名前。下書きの今の版に出した、まだ確定できる確認。
    pub fn active_confirmation(&self, now: Timestamp) -> Option<&ConfirmationId> {
        self.0.active_confirmation(now).map(|c| c.id())
    }

    /// 確認 `id` を確定した受領。
    pub fn receipt(&self, id: &ConfirmationId) -> Option<&Receipt> {
        self.0.receipt(id)
    }

    /// 下書きを、訂正・取消の対象 `change` とともに保存する。
    pub fn save(
        &mut self,
        session: &RequestKey,
        guard: Option<&DraftGuard>,
        input: RecordForm,
        change: Option<Change>,
        now: Timestamp,
    ) -> AppResult<Draft> {
        self.0
            .save(session, guard.map(DraftGuard::claim), input, change, now)
            .map_err(AppError::from)
    }

    pub fn discard(
        &mut self,
        guard: &DraftGuard,
        request: &RequestKey,
        now: Timestamp,
    ) -> AppResult<()> {
        self.0
            .discard(request, guard.claim(), now)
            .map_err(AppError::from)
    }

    /// 下書きを、訂正・取消の対象 `change` を持つ新しい下書き（`new_id` の最初の版）に置き換える。
    pub fn replace(
        &mut self,
        guard: &DraftGuard,
        request: &RequestKey,
        new_id: &RequestKey,
        input: RecordForm,
        change: Option<Change>,
        now: Timestamp,
    ) -> AppResult<Draft> {
        self.0
            .replace(request, guard.claim(), new_id, input, change, now)
            .map_err(AppError::from)
    }

    /// 下書きの版に対して、確認を出す。訂正・取消の規則（[`check_change`]）と計算（[`calculate`]）を通す。
    pub fn prepare(
        &mut self,
        guard: &DraftGuard,
        members: &[Member],
        now: Timestamp,
    ) -> AppResult<Confirmation> {
        self.0
            .prepare(
                guard.claim(),
                now,
                |d| check_change(&d.input().for_confirmation(d.target(), now), d.target()),
                |d| {
                    calculate(&d.input().for_confirmation(d.target(), now), members).map(
                        |preview| ConfirmationContent {
                            preview,
                            record_key: None,
                            recurring: d.input().recurring(),
                        },
                    )
                },
            )
            .map_err(|e| match e {
                PrepareError::Unavailable => AppError::Draft(DraftError::Unavailable),
                PrepareError::Content(e) => e,
            })
    }

    pub fn prepare_record(
        &mut self,
        guard: &DraftGuard,
        members: &[Member],
        now: Timestamp,
        fresh: impl FnOnce() -> AppResult<RecordKey>,
    ) -> AppResult<Confirmation> {
        let mut next = self.clone();
        let mut c = next.prepare(guard, members, now)?;
        if c.record_key().is_none() {
            c = c.with_record_key(fresh()?);
            next.0.restore_confirmation(c.clone());
        }
        *self = next;
        Ok(c)
    }

    /// 確定する。確認に内部の名前があればそれを使い、なければ `fresh` にする。
    /// `check` は、記録する前に受領を確かめる（台帳につながるかなど）。失敗したら何も変えない。
    /// すでに確定していたら、そのときの受領を返す（`check` は呼ばない）。
    pub fn confirm(
        &mut self,
        id: &str,
        guard: &DraftGuard,
        now: Timestamp,
        fresh: RecordKey,
        check: impl FnOnce(&Receipt) -> AppResult<()>,
    ) -> AppResult<Receipt> {
        let ready = match self.0.begin_confirm(id, guard.claim(), now)? {
            Confirming::Done(receipt) => return Ok(receipt),
            Confirming::Ready(ready) => ready,
        };
        let c = ready.confirmation();
        let kind = match c.target() {
            Some(target) => ReceiptKind::Changed {
                delta: change_delta(&target.before, c.preview(), target.intent),
                target: Box::new(target.clone()),
            },
            None => ReceiptKind::Registered {
                record: c.record_key().cloned().unwrap_or(fresh),
                no: None,
            },
        };
        let receipt = Receipt {
            recurring: c.recurring(),
            kind,
            confirmation: c.id().clone(),
            guard: Some(c.guard().clone()),
            preview: c.preview().clone(),
            at: now,
            delivery: Delivery::Pending,
        };
        check(&receipt)?;
        ready.commit(receipt.clone());
        Ok(receipt)
    }
}

/// 取消の確認を出す。`request` は取消のフォームを送った要求。確認の内容は、元の記録の今の版。
pub fn cancellation(
    request: &RequestKey,
    change: Change,
    now: Timestamp,
) -> AppResult<Confirmation> {
    let preview = change.before.clone();
    Confirmation::cancellation(request, change, preview.into(), now)
        .ok_or(AppError::Storage(StorageError::InvalidData))
}

/// 入力を確かめ、一人ずつの負担額と残高の増減を計算する。`members` は今の候補。
pub fn calculate(input: &RecordForm, members: &[Member]) -> AppResult<Preview> {
    let name = |id: &MemberId, missing: AppError| {
        members
            .iter()
            .find(|m| &m.id == id)
            .map(|m| Person::new(id.clone(), m.name.clone()))
            .ok_or(missing)
    };
    match input {
        RecordForm::Expense(form) | RecordForm::Recurring(_, form) => {
            let ids = members.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
            let expense = form.validate(&ids)?;
            let missing =
                AppError::Expense(roomshare_domain::expense::ExpenseInputError::CandidatesChanged);
            let payer = name(expense.terms().payer(), missing)?.name;
            let people = expense
                .lines()
                .into_iter()
                .map(|line| name(line.member(), missing))
                .collect::<AppResult<_>>()?;
            Ok(Preview::Expense {
                expense,
                payer,
                people,
            })
        }
        RecordForm::Adjustment(draft) => {
            let adjustment = draft.form.validate()?;
            let missing = AppError::Adjustment(AdjustmentError::CandidatesChanged);
            let people = [
                name(adjustment.terms().increase(), missing)?,
                name(adjustment.terms().decrease(), missing)?,
            ];
            Ok(Preview::Adjustment {
                adjustment,
                reference: draft.reference.clone(),
                people,
            })
        }
    }
}

/// 訂正・取消の下書きが、確認を出せる内容か。理由の規則、変えられない項目、訂正で何かが変わっているか。
pub fn check_change(input: &RecordForm, change: Option<&Change>) -> AppResult<()> {
    let Some(ch) = change else {
        return Ok(());
    };
    validate_reason(ch)?;
    check_fixed_terms(ch, input)?;
    match ch.intent {
        ChangeIntent::Cancel => Ok(()),
        ChangeIntent::Correct => {
            let unchanged = match (&ch.before, input) {
                (
                    Preview::Adjustment {
                        adjustment: before, ..
                    },
                    RecordForm::Adjustment(after),
                ) => validate_adjustment(&after.form)?.is_unchanged_from(before),
                (
                    Preview::Expense {
                        expense: before, ..
                    },
                    RecordForm::Expense(after) | RecordForm::Recurring(_, after),
                ) => before.matches_form(after)?,
                // 上で拒んだ組み合わせ。
                (
                    Preview::Adjustment { .. },
                    RecordForm::Expense(_) | RecordForm::Recurring(_, _),
                )
                | (Preview::Expense { .. }, RecordForm::Adjustment(_)) => false,
            };
            if unchanged {
                Err(ChangeError::Unchanged.into())
            } else {
                Ok(())
            }
        }
    }
}

/// 訂正で変えられない項目を変えていないか（残高調整の人と参照）。立替と残高調整は入れ替えられない。
pub fn check_fixed_terms(ch: &Change, input: &RecordForm) -> AppResult<()> {
    match (&ch.before, input) {
        (
            Preview::Adjustment {
                adjustment: before,
                reference,
                ..
            },
            RecordForm::Adjustment(after),
        ) if reference == &after.reference
            && after.form.increase == before.terms().increase().as_str()
            && after.form.decrease == before.terms().decrease().as_str() =>
        {
            Ok(())
        }
        (Preview::Expense { .. }, RecordForm::Expense(_) | RecordForm::Recurring(_, _)) => Ok(()),
        (
            Preview::Adjustment { .. },
            RecordForm::Adjustment(_) | RecordForm::Expense(_) | RecordForm::Recurring(_, _),
        )
        | (Preview::Expense { .. }, RecordForm::Adjustment(_)) => {
            Err(AdjustmentError::FixedTerms.into())
        }
    }
}

fn validate_adjustment(form: &AdjustmentForm) -> AppResult<Adjustment> {
    form.validate().map_err(AppError::from)
}

/// 訂正・取消の理由が規則に合うか。
pub fn validate_reason(ch: &Change) -> AppResult<()> {
    reason(ch).map(|_| ())
}

/// 訂正・取消の理由を確かめる。
pub fn reason(ch: &Change) -> AppResult<ChangeReason> {
    ChangeReason::parse_for(
        ch.family(),
        ch.intent,
        ch.reason.preset,
        &ch.reason.text,
        ch.recurring.is_some(),
    )
    .map_err(|_| AppError::Change(ChangeError::InvalidReason))
}

/// 訂正・取消で、一人ずつの残高がどれだけ変わるか。訂正で外れた人も含む。
pub fn change_delta(before: &Preview, after: &Preview, intent: ChangeIntent) -> Deltas {
    let before = before.deltas();
    let corrected = after.deltas();
    fn pairs(rows: &[(MemberId, ExactAmount)]) -> Vec<(&MemberId, &ExactAmount)> {
        rows.iter().map(|(m, v)| (m, v)).collect()
    }
    let after = match intent {
        ChangeIntent::Correct => After::Corrected(pairs(&corrected)),
        ChangeIntent::Cancel => After::Cancelled,
    };
    roomshare_domain::change::change_delta(pairs(&before), after)
        .into_iter()
        .collect()
}

pub mod delivery;
pub mod flow;
pub mod overview;
pub mod query;

#[cfg(test)]
mod tests;
