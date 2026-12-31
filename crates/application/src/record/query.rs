use crate::billing::{BillingRule, BillingSkip};
use crate::draft::ConfirmationId;
use crate::error::{invalid_data, StorageError};
use crate::ledger::{EventBody, LedgerEvent};
use crate::record::{AppResult, Member, Receipt};
use crate::settlement::checkpoint_balances;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::{Actor, BookId, ExactAmount};
use std::cmp::Reverse;

pub const HISTORY_PAGE_SIZE: usize = 10;

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait AccountingReadStore {
    fn book(&self) -> AppResult<BookId>;
    async fn members(&self) -> AppResult<Vec<Member>>;
    /// 台帳順に、内容を検証したイベントを返す。
    async fn events(&self) -> AppResult<Vec<LedgerEvent>>;
    async fn billing_skips(&self) -> AppResult<Vec<BillingSkip>>;
    /// 設定の番号順。
    async fn billing_rules(&self) -> AppResult<Vec<BillingRule>>;
    /// 既に作った請求回の月。
    async fn billing_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>>;
}

pub struct AccountingQueries<'a, S> {
    store: &'a S,
}

impl<'a, S: AccountingReadStore> AccountingQueries<'a, S> {
    pub fn new(store: &'a S) -> Self {
        Self { store }
    }

    pub async fn balances(&self) -> AppResult<Vec<BalanceRow>> {
        let members = self.store.members().await?;
        let events = self.store.events().await?;
        BalanceRow::of(&self.store.book()?, members, &events)
    }

    pub async fn history(&self, requested_page: usize) -> AppResult<HistoryPage> {
        let events = self.store.events().await?;
        let skips = self.store.billing_skips().await?;
        Ok(HistoryPage::new(events, skips, requested_page))
    }

    /// 存在しないID・読み取れない形のIDは、台帳の読み取りが成功した後に同じ失敗として扱う。
    pub async fn record_detail(&self, key: Option<&RecordKey>) -> AppResult<RecordDetail> {
        RecordDetail::find(self.store.events().await?, key)
    }

    /// 存在しないID・読み取れない形のIDは、台帳の読み取りが成功した後に同じ失敗として扱う。
    pub async fn change_detail(&self, id: Option<&ConfirmationId>) -> AppResult<Receipt> {
        let events = self.store.events().await?;
        let found = id
            .and_then(|id| {
                events
                    .into_iter()
                    .find(|event| event.confirmation() == id.as_str())
            })
            .ok_or(StorageError::ReceiptReadFailed)?;
        match found.into_body() {
            EventBody::Record(receipt) => Ok(*receipt),
            EventBody::Settlement(_) => Err(invalid_data()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceRow {
    pub member: Member,
    pub amount: ExactAmount,
}

impl BalanceRow {
    /// 読み出した台帳から、`members` の今の残高を出す。
    pub fn of(book: &BookId, members: Vec<Member>, events: &[LedgerEvent]) -> AppResult<Vec<Self>> {
        let values = checkpoint_balances(book, events)?;
        Ok(members
            .into_iter()
            .map(|member| {
                let amount = values
                    .get(member.id())
                    .cloned()
                    .unwrap_or_else(ExactAmount::zero);
                Self { member, amount }
            })
            .collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryItem {
    Event(LedgerEvent),
    Skip(BillingSkip),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryPage {
    items: Vec<HistoryItem>,
    index: usize,
    total_pages: usize,
}

impl HistoryPage {
    pub fn new(events: Vec<LedgerEvent>, skips: Vec<BillingSkip>, requested_page: usize) -> Self {
        let mut ordered = events
            .into_iter()
            .map(HistoryItem::Event)
            .chain(skips.into_iter().map(HistoryItem::Skip))
            .collect::<Vec<_>>();
        ordered.sort_by_key(|item| {
            Reverse(match item {
                HistoryItem::Event(event) => (event.recorded_at(), event.seq().get(), 0, 0),
                HistoryItem::Skip(skip) => (
                    skip.at,
                    skip.after.map(|seq| seq.get()).unwrap_or(0),
                    1,
                    skip.order,
                ),
            })
        });
        let total_pages = ordered.len().div_ceil(HISTORY_PAGE_SIZE);
        let index = requested_page.min(total_pages.saturating_sub(1));
        let items = ordered
            .into_iter()
            .skip(index.saturating_mul(HISTORY_PAGE_SIZE))
            .take(HISTORY_PAGE_SIZE)
            .collect();
        Self {
            items,
            index,
            total_pages,
        }
    }

    pub fn items(&self) -> &[HistoryItem] {
        &self.items
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn total_pages(&self) -> usize {
        self.total_pages
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordHistoryEntry {
    pub actor: Actor,
    pub receipt: Receipt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordDetail {
    latest: RecordHistoryEntry,
    earlier: Vec<RecordHistoryEntry>,
}

impl RecordDetail {
    pub fn find(events: Vec<LedgerEvent>, key: Option<&RecordKey>) -> AppResult<Self> {
        let key = key.ok_or(StorageError::ReceiptReadFailed)?;
        let mut earlier: Vec<_> = events
            .into_iter()
            .filter_map(|event| {
                let actor = event.actor();
                match event.into_body() {
                    EventBody::Record(receipt) if receipt.record() == key => {
                        Some(RecordHistoryEntry {
                            actor,
                            receipt: *receipt,
                        })
                    }
                    EventBody::Record(_) | EventBody::Settlement(_) => None,
                }
            })
            .collect();
        let latest = earlier.pop().ok_or(StorageError::ReceiptReadFailed)?;
        Ok(Self { latest, earlier })
    }

    pub fn latest(&self) -> &RecordHistoryEntry {
        &self.latest
    }

    pub fn history(&self) -> impl Iterator<Item = &RecordHistoryEntry> {
        self.earlier.iter().chain(std::iter::once(&self.latest))
    }

    pub fn has_earlier_entries(&self) -> bool {
        !self.earlier.is_empty()
    }
}

#[cfg(test)]
mod tests;
