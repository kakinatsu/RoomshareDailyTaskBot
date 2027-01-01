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
cancelled: string | null, occurrences: Array<Occurrence>, };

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
