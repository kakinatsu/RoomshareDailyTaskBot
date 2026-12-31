#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
//! アプリ層のエラー（AppError）ごとに、locales/ja.json のどのキーの文言になるか。
use roomshare_application::error::*;
use roomshare_domain::adjustment::AdjustmentInputError as A;
use roomshare_domain::expense::{ExpenseInputError as X, TermsError as T};
use roomshare_presentation::error::Text;

fn text(key: &str) -> String {
    let all: serde_json::Value = serde_json::from_str(include_str!("../locales/ja.json")).unwrap();
    all[key].as_str().unwrap_or_else(|| panic!("{key}")).into()
}

#[test]
fn every_app_error_shows_the_message_of_its_locale_key() {
    use AppError::*;
    let cases: Vec<(AppError, &str)> = vec![
        (IdUnavailable, "interaction.temporary_failure"),
        (Storage(StorageError::ReadFailed), "storage.read_failed"),
        (Storage(StorageError::InvalidData), "storage.invalid_data"),
        (
            Storage(StorageError::WriteStartFailed),
            "storage.write_start_failed",
        ),
        (Storage(StorageError::WriteUnknown), "storage.write_unknown"),
        (Storage(StorageError::Conflict), "storage.conflict"),
        (
            Storage(StorageError::ConfirmationReadFailed),
            "storage.confirmation_read_failed",
        ),
        (
            Storage(StorageError::ReceiptReadFailed),
            "storage.receipt_read_failed",
        ),
        (Draft(DraftError::Unavailable), "draft.unavailable"),
        (Draft(DraftError::AlreadyExists), "draft.already_exists"),
        (Draft(DraftError::AlreadyAdopted), "form.already_adopted"),
        (
            Confirmation(ConfirmationError::Mismatch),
            "confirmation.mismatch",
        ),
        (
            Confirmation(ConfirmationError::NotFound),
            "confirmation.not_found",
        ),
        (
            Confirmation(ConfirmationError::Expired),
            "confirmation.expired",
        ),
        (
            Confirmation(ConfirmationError::CannotCommit),
            "confirmation.cannot_commit",
        ),
        (Expense(X::Description), "expense.invalid_input"),
        (Expense(X::ExpenseDate), "expense.invalid_expense_date"),
        (Expense(X::Title), "expense.invalid_title"),
        (Expense(X::CandidatesChanged), "expense.candidates_changed"),
        (Expense(X::Terms(T::Malformed)), "expense.invalid_input"),
        (Expense(X::Terms(T::Split)), "expense.invalid_split"),
        (Expense(X::Terms(T::Ratios)), "expense.invalid_ratios"),
        (Expense(X::Terms(T::Amounts)), "expense.invalid_amounts"),
        (
            Expense(X::Terms(T::Participants)),
            "expense.invalid_participants",
        ),
        (Expense(X::Terms(T::Total)), "expense.invalid_total"),
        (Expense(X::Terms(T::Mismatch)), "expense.amounts_mismatch"),
        (
            Adjustment(AdjustmentError::Input(A::Reason)),
            "adjustment.invalid_input",
        ),
        (
            Adjustment(AdjustmentError::Input(A::Member)),
            "adjustment.invalid_input",
        ),
        (
            Adjustment(AdjustmentError::Input(A::SameMember)),
            "adjustment.invalid_input",
        ),
        (
            Adjustment(AdjustmentError::Input(A::Total)),
            "expense.invalid_total",
        ),
        (
            Adjustment(AdjustmentError::Shape),
            "adjustment.invalid_input",
        ),
        (
            Adjustment(AdjustmentError::FixedTerms),
            "adjustment.fixed_terms",
        ),
        (
            Adjustment(AdjustmentError::CandidatesChanged),
            "expense.candidates_changed",
        ),
        (Change(ChangeError::Unchanged), "change.unchanged"),
        (Change(ChangeError::InvalidReason), "change.invalid_reason"),
        (Change(ChangeError::Stale), "change.stale"),
        (Change(ChangeError::Cancelled), "change.cancelled"),
        (
            Form(FormError::SessionSaveFailed),
            "form.session_save_failed",
        ),
        (
            Form(FormError::SessionSaveUnknown),
            "form.session_save_unknown",
        ),
        (
            Form(FormError::SessionReadFailed),
            "form.session_read_failed",
        ),
        (
            Form(FormError::SessionUnavailable),
            "form.session_unavailable",
        ),
        (
            Form(FormError::UnsupportedVersion),
            "form.unsupported_version",
        ),
        (Form(FormError::AlreadySubmitted), "form.already_submitted"),
        (
            Form(FormError::ExpiredBeforeSave),
            "form.expired_before_save",
        ),
        (
            Settlement(SettlementError::Unavailable),
            "settlement.unavailable",
        ),
        (Settlement(SettlementError::Stale), "settlement.stale"),
        (Settlement(SettlementError::Empty), "settlement.empty"),
        (
            Settlement(SettlementError::ClosedChanged),
            "settlement.closed_changed",
        ),
        (
            Billing(BillingFlowError::InvalidSchedule),
            "billing.invalid_schedule",
        ),
        (
            Billing(BillingFlowError::InvalidEnding),
            "billing.invalid_ending",
        ),
        (
            Billing(BillingFlowError::AlreadyEnded),
            "billing.already_ended",
        ),
        (Members(MembersError::None), "member.none"),
        (Members(MembersError::ReadFailed), "member.read_failed"),
        (Bot(BotError::InvalidSettings), "bot.invalid_settings"),
        (Bot(BotError::PermissionsRetry), "bot.permissions_retry"),
        (
            Bot(BotError::PermissionsUnavailable),
            "bot.permissions_unavailable",
        ),
        (
            Bot(BotError::PermissionsRequired),
            "bot.permissions_required",
        ),
        (InteractionUnavailable, "interaction.unavailable"),
    ];
    for (error, key) in cases {
        assert_eq!(error.text(), text(key), "{error:?}");
    }
}

#[test]
fn domain_and_draft_errors_become_the_matching_app_errors() {
    use roomshare_application::draft::{ConfirmError, DiscardError, ReplaceError, SaveError};
    use roomshare_domain::settlement::SettlementConfirmError;
    let mismatch = AppError::Confirmation(ConfirmationError::Mismatch);
    let unavailable = AppError::Draft(DraftError::Unavailable);
    assert_eq!(AppError::from(DiscardError::Mismatch), mismatch);
    assert_eq!(AppError::from(DiscardError::Unavailable), unavailable);
    assert_eq!(AppError::from(ReplaceError::Mismatch), mismatch);
    assert_eq!(AppError::from(ReplaceError::Unavailable), unavailable);
    assert_eq!(AppError::from(ConfirmError::Mismatch), mismatch);
    assert_eq!(
        AppError::from(ConfirmError::NotFound),
        AppError::Confirmation(ConfirmationError::NotFound)
    );
    assert_eq!(
        AppError::from(ConfirmError::Expired),
        AppError::Confirmation(ConfirmationError::Expired)
    );
    assert_eq!(AppError::from(ConfirmError::Unavailable), unavailable);
    assert_eq!(AppError::from(SaveError::Unavailable), unavailable);
    assert_eq!(
        AppError::from(SaveError::AlreadyAdopted),
        AppError::Draft(DraftError::AlreadyAdopted)
    );
    assert_eq!(
        AppError::from(SaveError::AlreadyExists),
        AppError::Draft(DraftError::AlreadyExists)
    );
    assert_eq!(
        AppError::from(SettlementConfirmError::Unavailable),
        AppError::Settlement(SettlementError::Unavailable)
    );
    assert_eq!(
        AppError::from(SettlementConfirmError::Stale),
        AppError::Settlement(SettlementError::Stale)
    );
    assert_eq!(
        AppError::from(SettlementConfirmError::Empty),
        AppError::Settlement(SettlementError::Empty)
    );
}
