// crates/web の型から作るファイル。直すときは Rust の型を直し、
// UPDATE_TYPES=1 cargo test -p roomshare-web で作り直す。

export type Sign = "plus" | "zero" | "minus";

export type Fraction = { numerator: string, denominator: string, };

export type Amount = { sign: Sign, whole: string, fraction: Fraction | null, };

export type Moment = { day: string, time: string, };

export type Months = { first: string, last: string, };

export type Who = { "kind": "named", name: string, } | { "kind": "recurring" } | { "kind": "unknown" };

export type Balance = { member: string, 
/**
 * 停止中の人には、その状態を添えた名前。
 */
name: string, active: boolean, amount: Amount, };

export type Ledger = { balances: Array<Balance>, 
/**
 * 金額を待っている定期支払い。
 */
waiting: Array<WaitingBill>, 
/**
 * 新しい月の順。
 */
months: Array<Month>, 
/**
 * 探したときだけ、当てはまる有効な立替の件数と合計。
 */
found: Found | null, };

export type Found = { count: number, total: Amount, };

export type Month = { 
/**
 * `YYYY-MM`。
 */
month: string, 
/**
 * その月の有効な立替の合計。探したときは `null`。
 */
total: Amount | null, rows: Array<Line>, };

export type Line = { 
/**
 * `YYYY-MM-DD`。
 */
day: string, item: LineItem, };

export type LineItem = { "kind": "expense", record: string, title: string, months: Months | null, payer: string, amount: Amount, cancelled: boolean, } | { "kind": "adjustment", record: string, raised: string, lowered: string, amount: Amount, cancelled: boolean, } | { "kind": "settlement", settlement: string, transfers: Array<Transfer>, } | { "kind": "skip", rule: string, title: string, months: Months, actor: Who, at: Moment, };

export type Transfer = { from: string, to: string, amount: Amount, };

export type RecordDetail = { day: string, content: Content, cancelled: boolean, standing: SettlementState, 
/**
 * 登録から今まで、古い順。
 */
steps: Array<Step>, 
/**
 * 定期支払いの、これまでの回。新しい順。
 */
occurrences: Array<Occurrence>, };

export type Content = { "kind": "expense", title: string, months: Months | null, payer: string, amount: Amount, split: Split, shares: Array<Share>, memo: string, } | { "kind": "adjustment", raised: string, lowered: string, amount: Amount, reason: string, 
/**
 * もとにした記録。
 */
reference: Line | null, };

export type Share = { name: string, amount: Amount, };

export type Split = "equal" | "ratio" | "amounts";

export type SettlementState = { "kind": "open" } | { "kind": "settled", settlement: string, day: string, } | { "kind": "differenceOpen", settlement: string, day: string, };

export type Step = { at: Moment, actor: Who, action: Action, reason: Reason | null, 
/**
 * 直前の版から変わったところ。
 */
changes: Array<Change>, };

export type Action = "registered" | "corrected" | "cancelled";

export type Reason = { choice: ReasonChoice | null, text: string, };

export type ReasonChoice = "mistake" | "fullRefund" | "noCharge" | "other";

export type Change = { "field": "title", before: string, after: string, } | { "field": "amount", before: Amount, after: Amount, } | { "field": "payer", before: string, after: string, } | { "field": "split", before: Split, after: Split, } | { "field": "share", name: string, before: Amount, after: Amount, } | { "field": "day", before: string, after: string, } | { "field": "memo", before: string, after: string, } | { "field": "adjustmentReason", before: string, after: string, };

export type Occurrence = { months: Months, record: string, amount: Amount, 
/**
 * いちばん多い回を100とした割合。棒の長さに使う。
 */
percent: number, };

export type SettlementDetail = { at: Moment, actor: Who, transfers: Array<Transfer>, 
/**
 * 今の貸し借り。
 */
balances: Array<Balance>, 
/**
 * 精算に入った記録。どれも精算したときの内容で、日付の新しい順。
 */
included: Array<Included>, };

export type Included = { action: Action, line: Line, };

export type WaitingBill = { rule: string, title: string, months: Months, };

export type RecurringTable = { 
/**
 * 見ている月（`YYYY-MM`）。
 */
month: string, previous: string | null, next: string | null, columns: Array<Column>, rows: Array<RecurringRow>, };

export type Column = { month: string, 
/**
 * この月から始まる回の、登録した立替の合計。
 */
total: Amount, };

export type RecurringRow = { rule: string, title: string, payer: string, 
/**
 * 何か月ごとか。
 */
interval: number, 
/**
 * 列と同じ順。回のない月は `null`。
 */
cells: Array<Cell | null>, 
/**
 * 見ている月の回より前で、いちばん新しい登録済みの回。
 */
last: LastTime | null, };

export type Cell = { months: Months, 
/**
 * この列の月から始まる回か。前の月から続く回なら `false`。
 */
starts: boolean, status: OccurrenceStatus, };

export type OccurrenceStatus = { "kind": "scheduled", day: string, automatic: boolean, } | { "kind": "waiting" } | { "kind": "registered", record: string, amount: Amount, } | { "kind": "noCharge" } | { "kind": "cancelled" } | { "kind": "closed" };

export type LastTime = { months: Months, amount: Amount, 
/**
 * 見ている月の回と同じ額か。
 */
same: boolean, };

export type OccurrenceDetail = { title: string, months: Months, 
/**
 * 予定日。
 */
day: string, status: OccurrenceStatus, terms: Terms, 
/**
 * 請求なしにした操作。
 */
skip: SkipStep | null, 
/**
 * 取り消した立替。
 */
cancelled: string | null, occurrences: Array<Occurrence>, 
/**
 * この回でできること。なければ `null`。
 */
entry: BillEntry | null, };

export type SkipStep = { actor: Who, at: Moment, };

export type RuleDetail = { 
/**
 * `R-1` の形の番号。
 */
number: string, title: string, terms: Terms, interval: number, 
/**
 * 最初の回。
 */
first: Planned, next: Planned | null, 
/**
 * 終了していれば、最後に扱う回。
 */
ending: Months | null, occurrences: Array<Occurrence>, };

export type Planned = { months: Months, day: string, };

export type Terms = { 
/**
 * 予定日に自動で登録するか。しなければ、毎回金額を入れる。
 */
automatic: boolean, payer: string, 
/**
 * 自動で登録する額。
 */
amount: Amount | null, split: Split, shares: Array<TermShare>, memo: string, };

export type TermShare = { name: string, amount: Amount | null, ratio: string | null, };

export type Menu = { openTasks: number, };

export type TaskBoard = { open: Array<OpenTask>, 
/**
 * 最近終わったもの。
 */
finished: Array<FinishedTask>, };

export type OpenTask = { task: string, title: string, deadline: Deadline | null, assignees: Array<Who>, added: Done, };

export type FinishedTask = { task: string, title: string, 
/**
 * 完了ではなく、取りやめたか。
 */
cancelled: boolean, ended: Done, };

export type Done = { actor: Who, at: Moment, };

export type FinishedMonth = { month: string, rows: Array<FinishedTask>, };

export type Deadline = { day: string, 
/**
 * 時刻を決めていれば、その時刻。
 */
time: string | null, 
/**
 * 今の期限として示すときだけある。
 */
nearness: DeadlineNearness | null, };

export type DeadlineNearness = "overdue" | "today" | "tomorrow" | "later";

export type TaskDetail = { title: string, state: TaskStanding, deadline: Deadline | null, assignees: Array<Who>, memo: string, 
/**
 * 古い順。
 */
steps: Array<TaskStep>, };

export type TaskStanding = "open" | "done" | "cancelled";

export type TaskStep = { at: Moment, actor: Who, action: TaskStepAction, 
/**
 * 取りやめた理由。
 */
reason: string | null, changes: Array<TaskChange>, };

export type TaskStepAction = "added" | "changed" | "completed" | "reopened" | "cancelled" | "addUndone" | "changeUndone" | "completionUndone" | "reopeningUndone";

export type TaskChange = { "field": "title", before: string, after: string, } | { "field": "deadline", before: Deadline | null, after: Deadline | null, } | { "field": "assignees", before: Array<Who>, after: Array<Who>, } | { "field": "memo", before: string, after: string, };

export type ExpenseInput = { terms: TermsInput, 
/**
 * 立替日（`YYYY-MM-DD`）。
 */
day: string, memo: string, };

export type TermsInput = { title: string, amount: string, 
/**
 * 支払った人。選んでいなければ空。
 */
payer: string, split: Split, 
/**
 * 負担する人。
 */
shares: Array<ShareInput>, };

export type ShareInput = { member: string, 
/**
 * 分け方が金額なら額、比率なら比率。均等では使わない。
 */
value: string, };

export type NewExpense = { 
/**
 * 会計メンバーの版。登録するときに、そのまま送り返す。
 */
membersVersion: number, 
/**
 * 参加中の人、停止中の人の順。
 */
members: Array<Candidate>, input: ExpenseInput, };

export type Candidate = { member: string, name: string, };

export type ExpensePreview = { 
/**
 * 会計メンバーごと。まだ計算できなければ `null`。
 */
rows: Array<PreviewRow> | null, 
/**
 * 一人ずつ金額を決めるときの、残りの額。
 */
rest: Rest | null, 
/**
 * 定期支払いの、前の回との差。
 */
difference: Amount | null, 
/**
 * 登録できない理由。最初に見つかった1つ。
 */
problem: InputProblem | null, };

export type PreviewRow = { member: string, 
/**
 * 負担しない人は 0。
 */
share: Amount, 
/**
 * 今の貸し借り。
 */
before: Amount, 
/**
 * 確定した後の貸し借り。
 */
after: Amount, };

export type Rest = { 
/**
 * 決めた額が総額より多ければ、負になる。
 */
amount: Amount, 
/**
 * 残りの額を入れれば、ちょうど分け終わる人。
 */
last: string | null, };

export type InputProblem = "title" | "amount" | "payer" | "participants" | "ratios" | "amounts" | "mismatch" | "day" | "memo" | "unchanged" | "interval" | "firstMonth" | "firstDay";

export type PastExpense = { line: Line, terms: TermsInput, };

export type RegisterExpense = { 
/**
 * 入力を始めるときに作る ID。16バイトの乱数を、URL で使える Base64（パディングなし）で書く。
 */
operation: string, membersVersion: number, input: ExpenseInput, };

export type ExpenseToChange = { seen: SeenExpense, 
/**
 * 参加中の人、停止中の人の順。
 */
members: Array<Candidate>, input: ExpenseInput, 
/**
 * 今日（`YYYY-MM-DD`）。
 */
today: string, 
/**
 * 定期支払いの立替か。立替日は変えられない。
 */
recurring: boolean, 
/**
 * 取り消した後の貸し借り。会計メンバーごと。
 */
cancelled: Array<BalanceChange>, 
/**
 * 選べる取消の理由。
 */
reasons: Array<ReasonChoice>, };

export type SeenExpense = { record: string, version: number, settled: boolean, membersVersion: number, };

export type BalanceChange = { name: string, before: Amount, after: Amount, };

export type CorrectionToPreview = { record: string, input: ExpenseInput, };

export type CorrectExpense = { 
/**
 * [`RegisterExpense`] と同じ、操作の ID。
 */
operation: string, seen: SeenExpense, input: ExpenseInput, 
/**
 * 書かなくてもよい。
 */
reason: string, };

export type CancelExpense = { 
/**
 * [`RegisterExpense`] と同じ、操作の ID。
 */
operation: string, seen: SeenExpense, reason: ReasonChoice, 
/**
 * 理由が「その他」のときの説明。
 */
text: string, };

export type BillEntry = { seen: SeenBill, members: Array<Candidate>, 
/**
 * 登録するときの、はじめの入力。設定の内容と同じ。
 */
input: ExpenseInput, canRegister: boolean, canSkip: boolean, };

export type SeenBill = { rule: string, month: string, event: number | null, skip: number | null, membersVersion: number, };

export type BillToPreview = { rule: string, month: string, input: ExpenseInput | null, };

export type RegisterBill = { 
/**
 * [`crate::entry::RegisterExpense`] と同じ、操作の ID。
 */
operation: string, seen: SeenBill, input: ExpenseInput | null, };

export type SkipBill = { 
/**
 * [`crate::entry::RegisterExpense`] と同じ、操作の ID。
 */
operation: string, seen: SeenBill, };

export type RuleInput = { 
/**
 * 予定日に自動で登録するか。しなければ、毎回金額を入れる。
 */
automatic: boolean, terms: TermsInput, 
/**
 * 何か月ごとか。
 */
interval: string, 
/**
 * 最初の回の対象の月（`YYYY-MM`）。
 */
firstMonth: string, 
/**
 * 最初の回の予定日（`YYYY-MM-DD`）。
 */
firstDay: string, };

export type NewRule = { 
/**
 * 会計メンバーの版。作るときに、そのまま送り返す。
 */
membersVersion: number, members: Array<Candidate>, input: RuleInput, };

export type RulePreview = { expense: ExpensePreview, 
/**
 * はじめの3回。まだ決まらなければ空。
 */
planned: Array<Planned>, 
/**
 * 最初の予定日が先月以前のとき、作るとまとめて処理する回の数。
 */
late: number | null, 
/**
 * 同じ件名の定期支払いと重なる、最初の月。
 */
overlap: string | null, 
/**
 * 作れない理由。最初に見つかった1つ。
 */
problem: InputProblem | null, };

export type CreateRule = { 
/**
 * [`crate::entry::RegisterExpense`] と同じ、操作の ID。
 */
operation: string, membersVersion: number, input: RuleInput, 
/**
 * [`RulePreview::late`] を示したか。
 */
warned: boolean, };

export type Left = { months: Months, record: string, amount: Amount, };

export type RuleToEnd = { title: string, 
/**
 * 最後にできる回。古い順。
 */
choices: Array<Months>, 
/**
 * 選んでいる回。
 */
last: Months, 
/**
 * 選んだ回より後に、もう登録してある立替。新しい順。
 */
registered: Array<Left>, 
/**
 * 選んだ回より後で、金額を待っている回。終了すると登録できなくなる。
 */
waiting: Array<Months>, 
/**
 * 選んだ回の次の回。
 */
following: Months, };

export type EndRule = { 
/**
 * [`crate::entry::RegisterExpense`] と同じ、操作の ID。
 */
operation: string, rule: string, 
/**
 * 最後に扱う回の、最初の月。
 */
last: string, };

export type RuleSaved = { rule: string, 
/**
 * Discord に投稿できたか。できていなければ、あとで自動で送り直す。
 */
posted: boolean, };

export type Recorded = { line: Line, 
/**
 * Discord に投稿できたか。できていなければ、あとで自動で送り直す。
 */
posted: boolean, balances: Array<Balance>, };

export type NotRecorded = "input" | "membersChanged" | "recordChanged" | "alreadyUsed" | "cannotPost" | "postingUnknown" | "busy";
