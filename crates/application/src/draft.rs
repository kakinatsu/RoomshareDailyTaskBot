//! 立替・残高調整の、下書きから確認・受領までの移り変わり。
//!
//! 一人の利用者は、下書きを一つだけ持つ。下書きは、保存するたびに版が 1 増える。
//! 確認を出すと、その版の内容で 10 分だけ確定できる。確定すると受領になる。
//!
//! ```text
//! 保存 ──▶ 下書き（版 n） ──確認を出す──▶ 確認（保留中） ──確定──▶ 受領
//!            │  ▲                           │
//!            │  └──保存（版 n+1）            ├──期限切れ・失敗・下書きの破棄や置き換え
//!            └──破棄・置き換え               │  （新しい版を保存しても、古い版の確認は確定できない）
//!                                            ▼
//!                                         使えない確認
//! ```
//!
//! 同じ要求が二度届いても結果が一度だけになるよう、要求の鍵（[`RequestKey`]）ごとに結果を覚える
//! （保存・破棄・置き換え・確定）。二度目は、覚えた結果を返す。
//!
//! 入力・訂正の対象・確認の内容・受領の中身は、この型では中を見ない（型引数）。
//! 中を確かめる規則（金額や理由）は、呼ぶ側が [`Workspace::prepare`] に関数で渡す。
//! 取消かどうかだけは、訂正の対象の [`Target::intent`] で知る。
//!
//! 確定は二段で行う。[`Workspace::begin_confirm`] が確定できるかを確かめ、
//! 確かめた証しの [`Ready`] を返す。確定の手順で受領を記録できるのは [`Ready::commit`] だけで、
//! [`Ready`] は外で作れないので、確かめずに確定することはできない。
//! [`Workspace`] の項目は公開しない。保存層は `restore_*` で読み戻し、読むだけの関数で書き出す。

use roomshare_domain::change::ChangeIntent;
use roomshare_domain::revision::Revision;
use roomshare_domain::time::{Duration, Timestamp};
use std::collections::BTreeMap;

/// 下書きが使える長さ。最後に保存してから 24 時間。
pub const DRAFT_LIFETIME: Duration = Duration::from_millis(86_400_000);
/// 確認が使える長さ。出してから 10 分。
pub const CONFIRMATION_LIFETIME: Duration = Duration::from_millis(600_000);

/// 要求の鍵。フォームの送信やボタンの押下を一つずつ見分ける（中身は決めない）。
/// 下書きの名前にも使う（下書きは、それを作った要求の鍵で呼ぶ）。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestKey(String);

impl RequestKey {
    /// 空でなく、表示できる ASCII 文字だけなら鍵にする。
    pub fn parse(value: &str) -> Option<Self> {
        let fits = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic());
        fits.then(|| Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&crate::ids::SessionId> for RequestKey {
    fn from(id: &crate::ids::SessionId) -> Self {
        Self(id.as_str().into())
    }
}

/// どの下書きの、どの版か。古い版のボタンで操作されたことを見つけるために使う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftGuard {
    draft: RequestKey,
    revision: Revision,
}

impl DraftGuard {
    pub fn new(draft: RequestKey, revision: Revision) -> Self {
        Self { draft, revision }
    }

    /// 新しい下書きの最初の版。
    pub fn first(draft: RequestKey) -> Self {
        Self::new(draft, Revision::FIRST)
    }

    pub fn draft(&self) -> &RequestKey {
        &self.draft
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// この版を指す、操作の要求の形。
    pub fn claim(&self) -> GuardClaim<'_> {
        GuardClaim {
            draft: self.draft.as_str(),
            revision: self.revision.get(),
        }
    }

    /// 同じ下書きの次の版。版を使い切ったら `None`。
    fn next(&self) -> Option<Self> {
        Some(Self::new(self.draft.clone(), self.revision.next()?))
    }
}

/// 操作の要求に書かれていた下書きと版（未検証）。ボタンなど外から来るので、形は確かめない。
/// 今の下書きや確認と同じものを指しているかだけを見る。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardClaim<'a> {
    pub draft: &'a str,
    pub revision: u64,
}

impl GuardClaim<'_> {
    /// `guard` と同じ下書きの同じ版を指しているか。
    pub fn refers_to(&self, guard: &DraftGuard) -> bool {
        self.draft == guard.draft.as_str() && self.revision == guard.revision.get()
    }
}

/// 訂正・取消の対象。取消かどうかで、確定のときの扱いが変わる
/// （取消は下書きなしで確定でき、確定しても下書きを消さない）。
pub trait Target {
    fn intent(&self) -> ChangeIntent;
}

/// 下書き。`I` は入力、`T` は訂正・取消の対象（新しい記録なら `None`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft<I, T> {
    guard: DraftGuard,
    input: I,
    target: Option<T>,
    edited_at: Timestamp,
}

impl<I, T> Draft<I, T> {
    /// 新しい版の下書き。
    fn fresh(guard: DraftGuard, input: I, target: Option<T>, now: Timestamp) -> Self {
        Self::restore(guard, input, target, now)
    }

    /// 保存されていた下書きを読み戻す。
    pub fn restore(guard: DraftGuard, input: I, target: Option<T>, edited_at: Timestamp) -> Self {
        Self {
            guard,
            input,
            target,
            edited_at,
        }
    }

    pub fn guard(&self) -> &DraftGuard {
        &self.guard
    }
    pub fn input(&self) -> &I {
        &self.input
    }
    pub fn target(&self) -> Option<&T> {
        self.target.as_ref()
    }
    pub fn edited_at(&self) -> Timestamp {
        self.edited_at
    }
    pub fn into_parts(self) -> (DraftGuard, I, Option<T>, Timestamp) {
        (self.guard, self.input, self.target, self.edited_at)
    }

    /// `now` にまだ使えるか。最後の保存から [`DRAFT_LIFETIME`] の間は使える。
    /// 時計が戻って `now` が保存より前になっても、使えるままにする。
    pub fn is_live(&self, now: Timestamp) -> bool {
        before_end(now, self.edited_at, DRAFT_LIFETIME)
    }
}

/// `start` から `length` たった瞬間より前か。終わりが表せないほど先なら `true`。
fn before_end(now: Timestamp, start: Timestamp, length: Duration) -> bool {
    start.checked_add(length).is_none_or(|end| now < end)
}

/// 確認の名前。下書きと版と、出した時刻から作る。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConfirmationId(String);

impl ConfirmationId {
    /// `{下書き}-{版}-{出した時刻のミリ秒}`。同じ版で出し直しても、名前が変わる
    /// （期限切れの古いボタンが、新しい確認を確定しないようにするため）。
    fn issue(guard: &DraftGuard, now: Timestamp) -> Self {
        Self(format!(
            "{}-{}-{}",
            guard.draft.as_str(),
            guard.revision.get(),
            now.as_signed_unix_millis()
        ))
    }

    /// 取消の確認の名前。取消のフォームを送った要求の鍵をそのまま使う。
    fn for_request(request: &RequestKey) -> Self {
        Self(request.as_str().into())
    }

    /// 保存されていた名前を読み戻す。形は [`RequestKey`] と同じ。
    pub fn restore(value: &str) -> Option<Self> {
        RequestKey::parse(value).map(|key| Self(key.0))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationStatus {
    /// 確定を待っている。期限内なら確定できる。
    Pending,
    /// 確定に失敗したか、下書きが破棄・置き換えされた。もう確定できない。
    Failed,
}

/// 確認。`T` は訂正・取消の対象、`P` は利用者に見せた内容（負担額など）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmation<T, P> {
    id: ConfirmationId,
    guard: DraftGuard,
    target: Option<T>,
    pub(crate) preview: P,
    expires: Timestamp,
    status: ConfirmationStatus,
}

impl<T, P> Confirmation<T, P> {
    /// 保存されていた確認を読み戻す。
    pub fn restore(
        id: ConfirmationId,
        guard: DraftGuard,
        target: Option<T>,
        preview: P,
        expires: Timestamp,
        status: ConfirmationStatus,
    ) -> Self {
        Self {
            id,
            guard,
            target,
            preview,
            expires,
            status,
        }
    }

    /// 取消の確認を出す。取消は下書きを使わないので、要求の鍵を下書きの名前にした最初の版で持つ。
    /// 期限が表せないほど先になる時刻なら `None`。
    pub fn cancellation(
        request: &RequestKey,
        target: T,
        preview: P,
        now: Timestamp,
    ) -> Option<Self> {
        Some(Self {
            id: ConfirmationId::for_request(request),
            guard: DraftGuard::first(request.clone()),
            target: Some(target),
            preview,
            expires: now.checked_add(CONFIRMATION_LIFETIME)?,
            status: ConfirmationStatus::Pending,
        })
    }

    pub fn id(&self) -> &ConfirmationId {
        &self.id
    }
    pub fn guard(&self) -> &DraftGuard {
        &self.guard
    }
    pub fn target(&self) -> Option<&T> {
        self.target.as_ref()
    }
    pub fn content(&self) -> &P {
        &self.preview
    }
    pub fn expires(&self) -> Timestamp {
        self.expires
    }
    pub fn status(&self) -> ConfirmationStatus {
        self.status
    }

    /// `now` に確定できるか（保留中で、期限内）。
    pub fn is_usable(&self, now: Timestamp) -> bool {
        match self.status {
            ConfirmationStatus::Pending => now < self.expires,
            ConfirmationStatus::Failed => false,
        }
    }
}

/// 一人の利用者の、下書き・確認・受領と、要求ごとに覚えた結果。
/// `I` は入力、`T` は訂正・取消の対象、`P` は確認の内容、`R` は受領の中身。
///
/// 保存層が必要な分だけを読み込み（`restore_*`）、操作のあとに書き戻す（読むだけの関数で取り出す）。
/// 項目は公開しない。受領を記録できるのは確定の手順（[`Ready::commit`]）と、保存の読み戻しだけである。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace<I, T, P, R> {
    /// 今の下書き。期限切れでも、次に保存されるまでは残る。
    draft: Option<Draft<I, T>>,
    /// フォームの送信ごとに、保存した下書き。同じ送信は二度保存しない。
    adopted: BTreeMap<RequestKey, Draft<I, T>>,
    /// 破棄の要求ごとに、破棄した下書きの版。
    discarded: BTreeMap<RequestKey, DraftGuard>,
    /// 置き換えの要求ごとに、置き換えた下書きの版と、新しい下書き。
    replacements: BTreeMap<RequestKey, (DraftGuard, Draft<I, T>)>,
    /// 出した確認。
    confirmations: BTreeMap<ConfirmationId, Confirmation<T, P>>,
    /// 確定した確認ごとに、その版と受領。
    receipts: BTreeMap<ConfirmationId, (DraftGuard, R)>,
}

/// 保存の読み戻しと書き出し。規則は確かめない（保存したときに確かめてある）。
impl<I, T, P, R> Workspace<I, T, P, R> {
    /// 保存されていた今の下書き（期限切れも含む）から始める。
    pub fn restore(draft: Option<Draft<I, T>>) -> Self {
        Self {
            draft,
            ..Self::default()
        }
    }
    /// フォームの送信 `session` で保存した下書きを読み戻す。
    pub fn restore_adopted(&mut self, session: RequestKey, draft: Draft<I, T>) {
        self.adopted.insert(session, draft);
    }
    /// 破棄の要求 `request` で破棄した版を読み戻す。
    pub fn restore_discarded(&mut self, request: RequestKey, guard: DraftGuard) {
        self.discarded.insert(request, guard);
    }
    /// 置き換えの要求 `request` で置き換えた版と、新しい下書きを読み戻す。
    pub fn restore_replacement(
        &mut self,
        request: RequestKey,
        replaced: DraftGuard,
        draft: Draft<I, T>,
    ) {
        self.replacements.insert(request, (replaced, draft));
    }
    /// 出した確認を読み戻す。名前は確認が持つ。
    pub fn restore_confirmation(&mut self, confirmation: Confirmation<T, P>) {
        self.confirmations
            .insert(confirmation.id.clone(), confirmation);
    }
    /// 確定した確認の受領を読み戻す。
    pub fn restore_receipt(&mut self, id: ConfirmationId, guard: DraftGuard, receipt: R) {
        self.receipts.insert(id, (guard, receipt));
    }

    /// 今の下書き（期限切れも含む）。使えるものだけなら [`Workspace::current`]。
    pub fn draft(&self) -> Option<&Draft<I, T>> {
        self.draft.as_ref()
    }
    /// フォームの送信ごとに保存した下書き。
    pub fn adopted(&self) -> impl Iterator<Item = (&RequestKey, &Draft<I, T>)> {
        self.adopted.iter()
    }
    /// 破棄の要求ごとの、破棄した版。
    pub fn discarded(&self) -> impl Iterator<Item = (&RequestKey, &DraftGuard)> {
        self.discarded.iter()
    }
    /// 置き換えの要求ごとの、置き換えた版と新しい下書き。
    pub fn replacements(&self) -> impl Iterator<Item = (&RequestKey, &DraftGuard, &Draft<I, T>)> {
        self.replacements.iter().map(|(k, (g, d))| (k, g, d))
    }
    /// 出した確認（使えなくなったものも含む）。
    pub fn confirmations(&self) -> impl Iterator<Item = &Confirmation<T, P>> {
        self.confirmations.values()
    }
    /// 確定した確認ごとの、その版と受領。
    pub fn receipts(&self) -> impl Iterator<Item = (&ConfirmationId, &DraftGuard, &R)> {
        self.receipts.iter().map(|(k, (g, r))| (k, g, r))
    }
    /// 確認 `id` を確定した受領。
    pub fn receipt(&self, id: &ConfirmationId) -> Option<&R> {
        self.receipts.get(id).map(|(_, r)| r)
    }
}

impl<I, T, P, R> Default for Workspace<I, T, P, R> {
    fn default() -> Self {
        Self {
            draft: None,
            adopted: BTreeMap::new(),
            discarded: BTreeMap::new(),
            replacements: BTreeMap::new(),
            confirmations: BTreeMap::new(),
            receipts: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// このフォームの送信は、別の内容ですでに保存した。
    AlreadyAdopted,
    /// 指定の下書き（版）が、もう使えない。版を使い切った場合も含む。
    Unavailable,
    /// 新しく始めようとしたが、使える下書きがすでにある。
    AlreadyExists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscardError {
    /// この要求は、別の版に対してすでに行った。
    Mismatch,
    /// 指定の下書き（版）が、もう使えない。
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceError {
    /// この要求は、別の版に対してすでに行った。
    Mismatch,
    /// 指定の下書き（版）が、もう使えない。
    Unavailable,
}

/// 確認を出せない。`E` は内容の規則（金額・理由など）の誤り。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepareError<E> {
    /// 指定の下書き（版）が、もう使えない。期限が表せないほど先になる時刻も含む。
    Unavailable,
    /// 内容が規則に合わない。
    Content(E),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmError {
    /// この確認は、別の版としてすでに確定した。
    Mismatch,
    /// その名前の確認がない。
    NotFound,
    /// 確認が期限切れか、失敗したか、要求の版がこの確認の版と違う。
    Expired,
    /// 確認の元の下書き（版）が、もう使えない。
    Unavailable,
}

/// 確定の一段目の結果。
pub enum Confirming<'a, I, T, P, R> {
    /// すでに確定していた。そのときの受領。
    Done(R),
    Ready(Ready<'a, I, T, P, R>),
}

/// 確定できると確かめた証し。受領を記録するか（[`Ready::commit`]）、失敗にする（[`Ready::fail`]）。
/// どちらもせずに捨てれば、何も変わらない。
#[must_use = "確定するなら commit、失敗にするなら fail を呼ぶ"]
pub struct Ready<'a, I, T, P, R> {
    workspace: &'a mut Workspace<I, T, P, R>,
    confirmation: Confirmation<T, P>,
}

impl<I, T, P, R> Ready<'_, I, T, P, R>
where
    T: Target,
{
    /// 確定しようとしている確認。
    pub fn confirmation(&self) -> &Confirmation<T, P> {
        &self.confirmation
    }

    /// 受領を記録する。取消でなければ、下書きを消す（確定した下書きは使い終わった）。
    pub fn commit(self, receipt: R) {
        let Self {
            workspace,
            confirmation,
        } = self;
        if !is_cancel(confirmation.target()) {
            workspace.draft = None;
        }
        workspace.receipts.insert(
            confirmation.id.clone(),
            (confirmation.guard.clone(), receipt),
        );
    }

    /// 確定に失敗したことにする。この確認は、もう確定できない。
    pub fn fail(self) {
        if let Some(stored) = self.workspace.confirmations.get_mut(&self.confirmation.id) {
            stored.status = ConfirmationStatus::Failed;
        }
    }
}

fn is_cancel<T: Target>(target: Option<&T>) -> bool {
    target.is_some_and(|t| match t.intent() {
        ChangeIntent::Cancel => true,
        ChangeIntent::Correct => false,
    })
}

impl<I, T, P, R> Workspace<I, T, P, R>
where
    I: Clone + PartialEq,
    T: Clone + PartialEq + Target,
    P: Clone,
    R: Clone,
{
    /// `now` に使える下書き。
    pub fn current(&self, now: Timestamp) -> Option<&Draft<I, T>> {
        self.draft.as_ref().filter(|d| d.is_live(now))
    }

    /// `claim` が指す、`now` に使える下書き。
    fn guarded(&self, claim: GuardClaim<'_>, now: Timestamp) -> Option<&Draft<I, T>> {
        self.current(now).filter(|d| claim.refers_to(&d.guard))
    }

    /// 今の確認。下書きの今の版に対して出した、まだ確定できる確認。
    pub fn active_confirmation(&self, now: Timestamp) -> Option<&Confirmation<T, P>> {
        let draft = self.draft.as_ref()?;
        self.confirmations
            .values()
            .find(|c| c.is_usable(now) && c.guard == draft.guard)
    }

    /// 下書きを保存する。`claim` があれば、その版の次の版にする。なければ新しく始める。
    /// 同じフォームの送信（`session`）が同じ内容で二度届いたら、一度目の下書きを返す。
    pub fn save(
        &mut self,
        session: &RequestKey,
        claim: Option<GuardClaim<'_>>,
        input: I,
        target: Option<T>,
        now: Timestamp,
    ) -> Result<Draft<I, T>, SaveError> {
        // 一度使った送信からは、新しい下書きを作らない（期限や版より先に見る）。
        if let Some(old) = self.adopted.get(session) {
            return if old.input == input && old.target == target {
                Ok(old.clone())
            } else {
                Err(SaveError::AlreadyAdopted)
            };
        }
        let guard = match claim {
            Some(claim) => self
                .guarded(claim, now)
                .ok_or(SaveError::Unavailable)?
                .guard
                .next()
                .ok_or(SaveError::Unavailable)?,
            None => {
                if self.current(now).is_some() {
                    return Err(SaveError::AlreadyExists);
                }
                DraftGuard::first(session.clone())
            }
        };
        let draft = Draft::fresh(guard, input, target, now);
        self.draft = Some(draft.clone());
        self.adopted.insert(session.clone(), draft.clone());
        Ok(draft)
    }

    /// 下書きを破棄する。その下書きに出した確認は、すべて使えなくする。
    pub fn discard(
        &mut self,
        request: &RequestKey,
        claim: GuardClaim<'_>,
        now: Timestamp,
    ) -> Result<(), DiscardError> {
        if let Some(old) = self.discarded.get(request) {
            return if claim.refers_to(old) {
                Ok(())
            } else {
                Err(DiscardError::Mismatch)
            };
        }
        let guard = self
            .guarded(claim, now)
            .ok_or(DiscardError::Unavailable)?
            .guard
            .clone();
        self.draft = None;
        self.fail_confirmations_of(&guard);
        self.discarded.insert(request.clone(), guard);
        Ok(())
    }

    /// 下書きを、新しい下書き（`new_draft` の最初の版）に置き換える。
    /// 元の下書きに出した確認は、すべて使えなくする。
    pub fn replace(
        &mut self,
        request: &RequestKey,
        claim: GuardClaim<'_>,
        new_draft: &RequestKey,
        input: I,
        target: Option<T>,
        now: Timestamp,
    ) -> Result<Draft<I, T>, ReplaceError> {
        if let Some((old, draft)) = self.replacements.get(request) {
            return if claim.refers_to(old) {
                Ok(draft.clone())
            } else {
                Err(ReplaceError::Mismatch)
            };
        }
        let guard = self
            .guarded(claim, now)
            .ok_or(ReplaceError::Unavailable)?
            .guard
            .clone();
        self.fail_confirmations_of(&guard);
        let draft = Draft::fresh(DraftGuard::first(new_draft.clone()), input, target, now);
        self.draft = Some(draft.clone());
        self.replacements
            .insert(request.clone(), (guard, draft.clone()));
        Ok(draft)
    }

    /// `guard` と同じ下書きに出した確認を、版によらず使えなくする。
    fn fail_confirmations_of(&mut self, guard: &DraftGuard) {
        for c in self
            .confirmations
            .values_mut()
            .filter(|c| c.guard.draft == guard.draft)
        {
            c.status = ConfirmationStatus::Failed;
        }
    }

    /// 下書きの版に対して、確認を出す。
    /// 確かめる順は、下書きが使えるか → 内容の規則（`check`） → 出したままの確認があるか。
    /// 出したままの確認があればそれを返し、なければ内容（`preview`）を作って新しく出す。
    pub fn prepare<E>(
        &mut self,
        claim: GuardClaim<'_>,
        now: Timestamp,
        check: impl FnOnce(&Draft<I, T>) -> Result<(), E>,
        preview: impl FnOnce(&Draft<I, T>) -> Result<P, E>,
    ) -> Result<Confirmation<T, P>, PrepareError<E>> {
        let draft = self
            .guarded(claim, now)
            .ok_or(PrepareError::Unavailable)?
            .clone();
        check(&draft).map_err(PrepareError::Content)?;
        if let Some(old) = self
            .confirmations
            .values()
            .find(|c| c.guard == draft.guard && c.is_usable(now))
        {
            return Ok(old.clone());
        }
        let expires = now
            .checked_add(CONFIRMATION_LIFETIME)
            .ok_or(PrepareError::Unavailable)?;
        let confirmation = Confirmation {
            id: ConfirmationId::issue(&draft.guard, now),
            preview: preview(&draft).map_err(PrepareError::Content)?,
            expires,
            guard: draft.guard,
            target: draft.target,
            status: ConfirmationStatus::Pending,
        };
        self.confirmations
            .insert(confirmation.id.clone(), confirmation.clone());
        Ok(confirmation)
    }

    /// 確定の一段目。確定できるかを確かめる。
    /// 確かめる順は、確定済みか → 確認があるか → 確認が使えるか → 元の下書きが使えるか（取消を除く）。
    pub fn begin_confirm(
        &mut self,
        id: &str,
        claim: GuardClaim<'_>,
        now: Timestamp,
    ) -> Result<Confirming<'_, I, T, P, R>, ConfirmError> {
        let id = ConfirmationId::restore(id).ok_or(ConfirmError::NotFound)?;
        if let Some((guard, receipt)) = self.receipts.get(&id) {
            return if claim.refers_to(guard) {
                Ok(Confirming::Done(receipt.clone()))
            } else {
                Err(ConfirmError::Mismatch)
            };
        }
        let confirmation = self
            .confirmations
            .get(&id)
            .ok_or(ConfirmError::NotFound)?
            .clone();
        if !claim.refers_to(&confirmation.guard) || !confirmation.is_usable(now) {
            return Err(ConfirmError::Expired);
        }
        if !is_cancel(confirmation.target()) && self.guarded(claim, now).is_none() {
            return Err(ConfirmError::Unavailable);
        }
        Ok(Confirming::Ready(Ready {
            workspace: self,
            confirmation,
        }))
    }
}

#[cfg(test)]
mod tests;
