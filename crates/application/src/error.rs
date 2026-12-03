//! アプリ層のエラー。何が起きたかだけを持ち、日本語の文言は持たない。
//!
//! 文言に変えるのは表示層（`roomshare-presentation` の `error`）だけである。
//! ドメイン層の操作ごとのエラーは、そのまま包むか、意味の同じ変種へ移す。

use crate::draft::{ConfirmError, DiscardError, ReplaceError, SaveError};
use roomshare_domain::adjustment::AdjustmentInputError;
use roomshare_domain::billing::VariableSplitError;
use roomshare_domain::expense::{ExpenseInputError, TermsError};
use roomshare_domain::settlement::SettlementConfirmError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppError {
    IdUnavailable,
    Storage(StorageError),
    Draft(DraftError),
    Confirmation(ConfirmationError),
    Expense(ExpenseInputError),
    Adjustment(AdjustmentError),
    Change(ChangeError),
    Form(FormError),
    Settlement(SettlementError),
    Billing(BillingFlowError),
    Members(MembersError),
    Bot(BotError),
    /// この画面からは操作できない（メニューから開き直す）。
    InteractionUnavailable,
}

impl From<crate::ids::IdUnavailable> for AppError {
    fn from(_: crate::ids::IdUnavailable) -> Self {
        Self::IdUnavailable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    ReadFailed,
    /// 読めたが、保存内容が規則に合わない。
    InvalidData,
    /// 書き込みを始められなかった（書いていない）。
    WriteStartFailed,
    /// 書き込みの成否が分からない。
    WriteUnknown,
    Conflict,
    ConfirmationReadFailed,
    /// 受領（登録の結果）を読めなかった。
    ReceiptReadFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftError {
    /// 変わったか、終わったか、期限が切れた。
    Unavailable,
    /// 保存済みの下書きがあり、丸ごとは上書きしない。
    AlreadyExists,
    /// このフォームは提出済みで、同じフォームでは入力を変えられない。
    AlreadyAdopted,
    /// 続きを書く下書きがない。
    NotFound,
    /// 分け方が変わったので、この段の数値は入力できない。
    SplitChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationError {
    /// 確認が、今の下書きと一致しない。
    Mismatch,
    /// 確認が見つからない。
    NotFound,
    /// この確認では確定できない（期限切れなど）。
    Expired,
    /// 確定できなかった。登録はしていない。
    CannotCommit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustmentError {
    Input(AdjustmentInputError),
    /// 残高調整の項目がないか、立替だけの項目が混ざっている。
    Shape,
    /// 訂正で、人や参照元を変えようとした。
    FixedTerms,
    /// 入力の人が、今の会計メンバーにいない。
    CandidatesChanged,
}

/// 訂正・取消ができない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeError {
    /// 元の記録と同じ内容。
    Unchanged,
    /// 理由が規則に合わない。
    InvalidReason,
    /// 元の記録が、確認のあとに変わった。
    Stale,
    /// 元の記録はすでに取り消されている。
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormError {
    /// 準備を保存できなかった。
    SessionSaveFailed,
    /// 準備を保存できたか分からない。
    SessionSaveUnknown,
    /// 準備を読めなかった。
    SessionReadFailed,
    /// 準備がない（メニューから準備し直す）。
    SessionUnavailable,
    /// 準備の版に対応していない。
    UnsupportedVersion,
    AlreadySubmitted,
    /// 保存する前に、準備の期限が切れた。
    ExpiredBeforeSave,
    /// 準備の期限が切れた（続きの下書きもない）。
    Expired,
    /// 準備したときから、入力の候補（会計メンバー）が変わった。
    CandidatesChanged,
    /// 準備した画面とは別のチャンネルから使われた。
    OtherChannel(FormUse),
    /// 理由の欄がない。
    MissingReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormUse {
    Open,
    Submit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementError {
    /// 精算案が破棄済みか、確認の期限が切れた。
    Unavailable,
    /// 案を出したあとに、会計の記録や人が変わった。
    Stale,
    /// 精算の対象がない。
    Empty,
    /// 見ていた明細が、そのあと精算された。
    ClosedChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingFlowError {
    /// 周期・最初の対象月・初回処理予定日のいずれかが規則に合わない。
    InvalidSchedule,
    /// 終了の最後の対象月が最初の対象月より前か、周期に合わない。
    InvalidEnding,
    /// すでに終了している定期設定をもう一度終了しようとした。
    AlreadyEnded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembersError {
    /// 会計メンバーがいない。
    None,
    ReadFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotError {
    /// Bot の設定が誤っている。
    InvalidSettings,
    /// 投稿権限を確かめられなかった（もう一度確かめる）。
    PermissionsRetry,
    /// 投稿権限を確かめられなかった。
    PermissionsUnavailable,
    /// 会計チャンネルの権限が足りない。
    PermissionsRequired,
}

impl From<StorageError> for AppError {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}
impl From<DraftError> for AppError {
    fn from(e: DraftError) -> Self {
        Self::Draft(e)
    }
}
impl From<ConfirmationError> for AppError {
    fn from(e: ConfirmationError) -> Self {
        Self::Confirmation(e)
    }
}
impl From<ExpenseInputError> for AppError {
    fn from(e: ExpenseInputError) -> Self {
        Self::Expense(e)
    }
}
impl From<VariableSplitError> for AppError {
    fn from(e: VariableSplitError) -> Self {
        Self::Expense(e.into())
    }
}
impl From<TermsError> for AppError {
    fn from(e: TermsError) -> Self {
        Self::Expense(ExpenseInputError::Terms(e))
    }
}
impl From<AdjustmentError> for AppError {
    fn from(e: AdjustmentError) -> Self {
        Self::Adjustment(e)
    }
}
impl From<AdjustmentInputError> for AppError {
    fn from(e: AdjustmentInputError) -> Self {
        Self::Adjustment(AdjustmentError::Input(e))
    }
}
impl From<ChangeError> for AppError {
    fn from(e: ChangeError) -> Self {
        Self::Change(e)
    }
}
impl From<FormError> for AppError {
    fn from(e: FormError) -> Self {
        Self::Form(e)
    }
}
impl From<SettlementError> for AppError {
    fn from(e: SettlementError) -> Self {
        Self::Settlement(e)
    }
}
impl From<BillingFlowError> for AppError {
    fn from(e: BillingFlowError) -> Self {
        Self::Billing(e)
    }
}
impl From<MembersError> for AppError {
    fn from(e: MembersError) -> Self {
        Self::Members(e)
    }
}
impl From<BotError> for AppError {
    fn from(e: BotError) -> Self {
        Self::Bot(e)
    }
}

impl From<SettlementConfirmError> for AppError {
    fn from(e: SettlementConfirmError) -> Self {
        Self::Settlement(match e {
            SettlementConfirmError::Unavailable => SettlementError::Unavailable,
            SettlementConfirmError::Stale => SettlementError::Stale,
            SettlementConfirmError::Empty => SettlementError::Empty,
        })
    }
}

impl From<SaveError> for AppError {
    fn from(e: SaveError) -> Self {
        Self::Draft(match e {
            SaveError::AlreadyAdopted => DraftError::AlreadyAdopted,
            SaveError::Unavailable => DraftError::Unavailable,
            SaveError::AlreadyExists => DraftError::AlreadyExists,
        })
    }
}

impl From<DiscardError> for AppError {
    fn from(e: DiscardError) -> Self {
        match e {
            DiscardError::Mismatch => ConfirmationError::Mismatch.into(),
            DiscardError::Unavailable => DraftError::Unavailable.into(),
        }
    }
}

impl From<ReplaceError> for AppError {
    fn from(e: ReplaceError) -> Self {
        match e {
            ReplaceError::Mismatch => ConfirmationError::Mismatch.into(),
            ReplaceError::Unavailable => DraftError::Unavailable.into(),
        }
    }
}

impl From<ConfirmError> for AppError {
    fn from(e: ConfirmError) -> Self {
        match e {
            ConfirmError::Mismatch => ConfirmationError::Mismatch.into(),
            ConfirmError::NotFound => ConfirmationError::NotFound.into(),
            ConfirmError::Expired => ConfirmationError::Expired.into(),
            ConfirmError::Unavailable => DraftError::Unavailable.into(),
        }
    }
}

/// 保存内容が規則に合わない。読み戻しで使う。
pub fn invalid_data() -> AppError {
    StorageError::InvalidData.into()
}
