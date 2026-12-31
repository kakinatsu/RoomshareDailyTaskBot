// crates/web の型から作るファイル。直すときは Rust の型を直し、
// UPDATE_TYPES=1 cargo test -p roomshare-web で作り直す。

export type Sign = "plus" | "zero" | "minus";

export type Fraction = { numerator: string, denominator: string, };

export type Amount = { sign: Sign, whole: string, fraction: Fraction | null, };

export type Moment = { day: string, time: string, };

export type Months = { first: string, last: string, };

export type Who = { "kind": "named", name: string, } | { "kind": "recurring" } | { "kind": "unknown" };

export type Balance = { member: string, name: string, active: boolean, amount: Amount, };

export type Ledger = { balances: Array<Balance>, 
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

export type Change = { "field": "title", before: string, after: string, } | { "field": "amount", before: Amount, after: Amount, } | { "field": "payer", before: string, after: string, } | { "field": "split", before: Split, after: Split, } | { "field": "share", name: string, before: Amount, after: Amount, } | { "field": "day", before: string, after: string, } | { "field": "memo", before: string, after: string, } | { "field": "raised", before: string, after: string, } | { "field": "lowered", before: string, after: string, } | { "field": "adjustmentReason", before: string, after: string, };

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
 * 精算に入った記録。新しい順。
 */
included: Array<Included>, };

export type Included = { action: Action, line: Line, };
