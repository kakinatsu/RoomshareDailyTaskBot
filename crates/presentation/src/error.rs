//! アプリ層のエラーを、利用者に見せる日本語の文言にする。アプリ層は [`AppError`] だけを返し、文言を持たない。

use roomshare_application::error::*;
use roomshare_domain::adjustment::AdjustmentInputError;
use roomshare_domain::billing::VariableSplitError;
use roomshare_domain::expense::{ExpenseInputError, TermsError};

/// 利用者に見せる文言。
pub trait Text {
    fn text(self) -> &'static str;
}

impl Text for AppError {
    fn text(self) -> &'static str {
        match self {
            Self::IdUnavailable => ja!("interaction.temporary_failure"),
            Self::Storage(e) => storage(e),
            Self::Draft(e) => draft(e),
            Self::Confirmation(e) => confirmation(e),
            Self::Expense(e) => expense(e),
            Self::Adjustment(e) => adjustment(e),
            Self::Change(e) => change(e),
            Self::Form(e) => form(e),
            Self::Settlement(e) => settlement(e),
            Self::Billing(e) => billing(e),
            Self::Members(e) => members(e),
            Self::Bot(e) => bot(e),
            Self::InteractionUnavailable => ja!("interaction.unavailable"),
        }
    }
}

fn storage(e: StorageError) -> &'static str {
    match e {
        StorageError::ReadFailed => ja!("storage.read_failed"),
        StorageError::InvalidData => ja!("storage.invalid_data"),
        StorageError::WriteStartFailed => ja!("storage.write_start_failed"),
        StorageError::WriteUnknown => ja!("storage.write_unknown"),
        StorageError::Conflict => ja!("storage.conflict"),
        StorageError::ConfirmationReadFailed => ja!("storage.confirmation_read_failed"),
        StorageError::ReceiptReadFailed => ja!("storage.receipt_read_failed"),
    }
}

fn draft(e: DraftError) -> &'static str {
    match e {
        DraftError::Unavailable => ja!("draft.unavailable"),
        DraftError::AlreadyExists => ja!("draft.already_exists"),
        DraftError::AlreadyAdopted => ja!("form.already_adopted"),
        DraftError::NotFound => ja!("draft.not_found"),
        DraftError::SplitChanged => ja!("draft.split_changed"),
    }
}

fn confirmation(e: ConfirmationError) -> &'static str {
    match e {
        ConfirmationError::Mismatch => ja!("confirmation.mismatch"),
        ConfirmationError::NotFound => ja!("confirmation.not_found"),
        ConfirmationError::Expired => ja!("confirmation.expired"),
        ConfirmationError::CannotCommit => ja!("confirmation.cannot_commit"),
    }
}

fn expense(e: ExpenseInputError) -> &'static str {
    match e {
        ExpenseInputError::Description => ja!("expense.invalid_input"),
        ExpenseInputError::ExpenseDate => ja!("expense.invalid_expense_date"),
        ExpenseInputError::Title => ja!("expense.invalid_title"),
        ExpenseInputError::CandidatesChanged => ja!("expense.candidates_changed"),
        ExpenseInputError::Terms(e) => terms(e),
        ExpenseInputError::VariableSplit(VariableSplitError::Amounts) => {
            ja!("billing.invalid_variable_split")
        }
    }
}

fn terms(e: TermsError) -> &'static str {
    match e {
        TermsError::Malformed => ja!("expense.invalid_input"),
        TermsError::Split => ja!("expense.invalid_split"),
        TermsError::Ratios => ja!("expense.invalid_ratios"),
        TermsError::Amounts => ja!("expense.invalid_amounts"),
        TermsError::Participants => ja!("expense.invalid_participants"),
        TermsError::Total => ja!("expense.invalid_total"),
        TermsError::Mismatch => ja!("expense.amounts_mismatch"),
    }
}

fn adjustment(e: AdjustmentError) -> &'static str {
    match e {
        AdjustmentError::Input(
            AdjustmentInputError::Reason
            | AdjustmentInputError::Member
            | AdjustmentInputError::SameMember,
        )
        | AdjustmentError::Shape => ja!("adjustment.invalid_input"),
        AdjustmentError::Input(AdjustmentInputError::Total) => ja!("expense.invalid_total"),
        AdjustmentError::FixedTerms => ja!("adjustment.fixed_terms"),
        AdjustmentError::CandidatesChanged => ja!("expense.candidates_changed"),
    }
}

fn change(e: ChangeError) -> &'static str {
    match e {
        ChangeError::Unchanged => ja!("change.unchanged"),
        ChangeError::InvalidReason => ja!("change.invalid_reason"),
        ChangeError::Stale => ja!("change.stale"),
        ChangeError::Cancelled => ja!("change.cancelled"),
    }
}

fn form(e: FormError) -> &'static str {
    match e {
        FormError::SessionSaveFailed => ja!("form.session_save_failed"),
        FormError::SessionSaveUnknown => ja!("form.session_save_unknown"),
        FormError::SessionReadFailed => ja!("form.session_read_failed"),
        FormError::SessionUnavailable => ja!("form.session_unavailable"),
        FormError::UnsupportedVersion => ja!("form.unsupported_version"),
        FormError::AlreadySubmitted => ja!("form.already_submitted"),
        FormError::ExpiredBeforeSave => ja!("form.expired_before_save"),
        FormError::Expired => ja!("preparation.expired"),
        FormError::CandidatesChanged => ja!("form.candidates_changed"),
        FormError::OtherChannel(FormUse::Open) => ja!("form.open_original_channel"),
        FormError::OtherChannel(FormUse::Submit) => ja!("form.submit_original_channel"),
        FormError::MissingReason => ja!("form.missing_text"),
    }
}

fn settlement(e: SettlementError) -> &'static str {
    match e {
        SettlementError::Unavailable => ja!("settlement.unavailable"),
        SettlementError::Stale => ja!("settlement.stale"),
        SettlementError::Empty => ja!("settlement.empty"),
        SettlementError::ClosedChanged => ja!("settlement.closed_changed"),
    }
}

fn billing(e: BillingFlowError) -> &'static str {
    match e {
        BillingFlowError::InvalidSchedule => ja!("billing.invalid_schedule"),
        BillingFlowError::InvalidEnding => ja!("billing.invalid_ending"),
        BillingFlowError::AlreadyEnded => ja!("billing.already_ended"),
    }
}

fn members(e: MembersError) -> &'static str {
    match e {
        MembersError::None => ja!("member.none"),
        MembersError::ReadFailed => ja!("member.read_failed"),
    }
}

fn bot(e: BotError) -> &'static str {
    match e {
        BotError::InvalidSettings => ja!("bot.invalid_settings"),
        BotError::PermissionsRetry => ja!("bot.permissions_retry"),
        BotError::PermissionsUnavailable => ja!("bot.permissions_unavailable"),
        BotError::PermissionsRequired => ja!("bot.permissions_required"),
    }
}

/// 表示層で起きた問題。アプリ層のエラーか、表示層だけが知る文言（Discord の形式の誤りなど）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    App(AppError),
    Ui(&'static str),
}

impl Problem {
    pub fn text(self) -> &'static str {
        match self {
            Self::App(e) => e.text(),
            Self::Ui(text) => text,
        }
    }
}

impl<E: Into<AppError>> From<E> for Problem {
    fn from(e: E) -> Self {
        Self::App(e.into())
    }
}

pub type UiResult<T> = Result<T, Problem>;
