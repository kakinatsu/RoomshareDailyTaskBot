import { type FocusEvent, type ReactNode, useEffect, useRef, useState } from 'react';
import type {
  Amount,
  Candidate,
  ExpenseInput,
  ExpensePreview,
  ExpenseToChange,
  InputProblem,
  NewExpense,
  PastExpense,
  Rest,
  Split,
  TermsInput,
} from './api-types.ts';
import { correctionOf, type Entry, type ExpenseFields, fieldsOf, NEW_EXPENSE, termsOf, useEntry, withTerms } from './entry.tsx';
import { digits, grouped, longDay, shortDay, SPLITS, yen } from './format.ts';
import { Loaded, useSettled } from './LedgerPage.tsx';
import { Differences, words } from './RecordView.tsx';
import { useLatest, useRemote } from './remote.ts';
import { NOT_CHANGEABLE, Notice, Result, SettledNote, StageNotice, Submit, Unconfirmed } from './Stages.tsx';
import type { Request } from './submit.ts';

/** 立替を登録する画面。 */
export function ExpensePage() {
  const { entry, recorded, sent, start, close } = useEntry<ExpenseFields>(NEW_EXPENSE);
  const { remote, reload } = useRemote<NewExpense>('/api/expense/new', { moment: String(sent) });
  const latest = useLatest(remote);
  const empty = entry === null && recorded === null;
  useEffect(() => {
    if (latest) start(fieldsOf(latest.input));
  }, [latest, empty, start]);
  if (recorded) {
    return (
      <Result title="登録しました" recorded={recorded}>
        <button type="button" onClick={close}>続けて登録する</button>
      </Result>
    );
  }
  return (
    <article className="detail">
      <h1>立替を登録</h1>
      {!latest ? (
        <Loaded remote={remote} reload={reload}>{() => null}</Loaded>
      ) : latest.members.length === 0 ? (
        <p>会計メンバーがいません。Discord で会計メンバーに参加してから使ってください。</p>
      ) : (
        entry && (
          <Form
            address={NEW_EXPENSE}
            entry={entry}
            members={latest.members}
            today={latest.input.day}
            kind="new"
            verb="登録"
            previewed={(input) => ({ path: '/api/expense/preview', body: input })}
            request={(input) => ({
              path: '/api/expense',
              body: { operation: entry.operation, membersVersion: latest.membersVersion, input },
            })}
          />
        )
      )}
    </article>
  );
}

/** 立替 `id` を訂正する画面。 */
export function CorrectionPage({ id }: { id: string }) {
  const address = correctionOf(id);
  const { entry, recorded, sent, start, restart, edit, send } = useEntry<ExpenseFields>(address);
  const { remote, reload } = useRemote<ExpenseToChange>(`/api/expense/change?${new URLSearchParams({ id })}`, {
    moment: String(sent),
  });
  const latest = useLatest(remote);
  const empty = entry === null && recorded === null;
  useEffect(() => {
    if (latest) start(fieldsOf(latest.input, latest));
  }, [latest, empty, start]);
  if (recorded) return <Result title="訂正しました" recorded={recorded} />;
  if (entry && !latest && entry.stage.state !== 'editing') {
    return <Unconfirmed title="立替を訂正" verb="訂正" stage={entry.stage} retry={(request) => void send(request, entry.stage)} />;
  }
  if (!latest || !entry || (remote.state === 'missing' && entry.stage.state === 'editing')) {
    return <Loaded remote={remote} reload={reload} missing={NOT_CHANGEABLE}>{() => null}</Loaded>;
  }
  const { origin } = entry.fields;
  const before = origin?.seen;
  const changed =
    entry.stage.state === 'editing' &&
    (before?.version !== latest.seen.version || before.settled !== latest.seen.settled);
  return (
    <article className="detail">
      <h1>立替を訂正</h1>
      {!entry.fields.whole && <p>{entry.fields.terms.title}</p>}
      {latest.seen.settled && <SettledNote />}
      {changed && origin && (
        <Notice title="この立替は、入力している間に変わりました">
          <OthersChanges before={origin} after={latest} />
          まだ訂正していません。そのまま続けると、打った内容に置き換わります。
          <span className="actions">
            <button type="button" onClick={() => restart(fieldsOf(latest.input, latest))}>
              今の内容から入力し直す
            </button>
            <button type="button" onClick={() => edit(() => ({ origin: latest }))}>
              打った内容のまま続ける
            </button>
          </span>
        </Notice>
      )}
      <Form
        address={address}
        entry={entry}
        members={latest.members}
        today={latest.today}
        kind="correction"
        parts={entry.fields.whole ? 'all' : 'amount'}
        verb="訂正"
        blocked={changed}
        fixedDay={latest.recurring}
        previewed={(input) => ({ path: '/api/expense/correct/preview', body: { record: id, input } })}
        request={(input) => ({
          path: '/api/expense/correct',
          body: { operation: entry.operation, seen: latest.seen, input, reason: entry.fields.reason },
        })}
      >
        {!entry.fields.whole && (
          <button type="button" className="plain" onClick={() => edit(() => ({ whole: true }))}>
            金額のほかも変える
          </button>
        )}
      </Form>
    </article>
  );
}

/** 入力を始めてから、ほかの人が変えたこと。 */
function OthersChanges({ before, after }: { before: ExpenseToChange; after: ExpenseToChange }) {
  const nameOf = (id: string) => after.members.find(({ member }) => member === id)?.name ?? '';
  const facts = ({ input: { terms, day, memo } }: ExpenseToChange) => ({
    件名: terms.title,
    金額: `${grouped(terms.amount)}円`,
    支払った人: nameOf(terms.payer),
    負担: `${SPLITS[terms.split]}：${terms.shares.map(({ member, value }) => `${nameOf(member)} ${grouped(value)}`.trim()).join('、')}`,
    立替日: longDay(day),
    メモ: memo,
  });
  const now = Object.entries(facts(after));
  const was = Object.values(facts(before));
  const differences = now.flatMap(([name, value], index) =>
    value === was[index] ? [] : [words(name, { before: was[index] ?? '', after: value })],
  );
  return (
    <>
      <Differences differences={differences} />
      {before.seen.settled !== after.seen.settled && '精算に入りました。'}
    </>
  );
}

/** 立替の内容を入れて、確定する欄。 */
export function Form(props: {
  address: string;
  entry: Entry<ExpenseFields>;
  members: Candidate[];
  /** 定期支払いでは立替日を出さないので、`null`。 */
  today: string | null;
  kind: 'new' | 'correction' | 'bill';
  /** 打てる欄。 */
  parts?: 'all' | 'amount' | 'none';
  verb: '登録' | '訂正';
  /** 確定の途中の案内で使う、操作の名前。 */
  stageVerb?: string;
  /** ほかに確かめることがあり、まだ確定できない。 */
  blocked?: boolean;
  /** 立替日を変えられない。 */
  fixedDay?: boolean;
  previewed: (input: ExpenseInput) => { path: string; body: unknown };
  request: (input: ExpenseInput) => Request;
  /** 確定を押したとき。 */
  sending?: () => void;
  /** 負担の表の下に置くもの。 */
  children?: ReactNode;
}) {
  const { address, entry, members, today, kind, parts = 'all', verb, stageVerb = verb } = props;
  const { blocked = false, fixedDay = false, previewed, request, sending, children } = props;
  const { sent, edit, send } = useEntry<ExpenseFields>(address);
  const { terms, sharing, day, memo, reason } = entry.fields;
  const { stage } = entry;
  const correcting = kind === 'correction';
  const whole = parts === 'all';
  const input: ExpenseInput = {
    terms: termsOf(entry.fields, members),
    day,
    memo,
  };
  const wanted = previewed(input);
  const body = JSON.stringify(wanted.body);
  const calculation = useRemote<ExpensePreview>(wanted.path, { moment: String(sent), body: useSettled(body, 150) });
  const calculated = calculation.remote.state === 'ready' ? calculation.remote : null;
  const preview = calculated?.content;
  /** 今の入力について計算した結果が、出ているか。 */
  const settled = calculated !== null && !calculated.stale && calculated.body === body;

  const change = (part: Partial<typeof terms>) => edit((now) => ({ terms: { ...now.terms, ...part } }));

  // 欄で Enter を押しただけでは確定しないよう、送信ボタン（type="submit"）は置かない。
  return (
    <form className="entry" onSubmit={(event) => event.preventDefault()}>
      {!blocked && <StageNotice stage={stage} verb={stageVerb} />}
      <fieldset disabled={stage.state !== 'editing'}>
        {whole && (
          <TitleAndAmount
            title={terms.title}
            amount={terms.amount}
            change={change}
            recall={kind === 'new' ? (past) => edit((now) => withTerms(now, past)) : null}
          />
        )}
        {parts === 'amount' && (
          <label>
            金額（円）
            <input
              value={terms.amount}
              inputMode="numeric"
              autoComplete="off"
              onChange={(event) => change({ amount: event.target.value })}
            />
          </label>
        )}
        {preview?.difference && parts !== 'none' && <p role="status">{comparison(preview.difference)}</p>}
        {whole && <Payer members={members} payer={terms.payer} choose={(payer) => change({ payer })} />}
        <Sharing
          members={whole ? members : members.filter(({ member }) => sharing.includes(member) || terms.payer === member)}
          fields={entry.fields}
          splits={whole ? ALL_SPLITS : []}
          columns={correcting ? 'changes' : 'balances'}
          preview={preview}
          settled={settled}
          edit={edit}
        >
          {correcting ? '貸し借りは、上が今の額、下が訂正した後の額です。' : '貸し借りは、登録した後の額です。'}
          ＋は受け取る額、−は払う額です。
        </Sharing>
        {whole && (
          <div className="extras">
            {today !== null && (
              <Day day={day} today={today} change={fixedDay ? null : (next) => edit(() => ({ day: next }))} />
            )}
            <Memo memo={memo} change={(next) => edit(() => ({ memo: next }))} />
          </div>
        )}
        {children}
        {correcting && (
          <label>
            理由（書かなくてもかまいません）
            <input
              value={reason}
              maxLength={200}
              autoComplete="off"
              onChange={(event) => edit(() => ({ reason: event.target.value }))}
            />
          </label>
        )}
      </fieldset>
      {calculation.remote.state === 'failed' && (
        <div className="failed" role="alert">
          <p>計算できませんでした。通信の状態を確かめてください。</p>
          <button type="button" onClick={calculation.reload}>もう一度計算する</button>
        </div>
      )}
      <Submit
        stage={stage}
        verb={`${verb}する`}
        ready={settled && preview?.problem === null && !blocked}
        problem={preview?.problem && PROBLEMS[preview.problem]}
        confirm={() => {
          sending?.();
          void send(request(input), stage);
        }}
        retry={(unknown) => void send(unknown, stage)}
      />
    </form>
  );
}

function comparison(difference: Amount): string {
  if (difference.sign === 'zero') return '前回と同じ額です。';
  const size = yen({ ...difference, sign: 'plus' });
  return difference.sign === 'plus' ? `前回より${size}多い額です。` : `前回より${size}少ない額です。`;
}

export const PROBLEMS: Record<InputProblem, string> = {
  title: '件名を入れてください。',
  amount: '金額を、1円以上の整数で入れてください。',
  payer: '支払った人を選んでください。',
  participants: '負担する人を選んでください。',
  ratios: '負担する人それぞれの比率を、0より大きい数で入れてください。',
  amounts: '負担する人それぞれの額を、0円以上の整数で入れてください。',
  mismatch: '負担の合計を、金額と同じにしてください。',
  day: '立替日を入れてください。',
  memo: 'メモを短くしてください。',
  unchanged: '変えたところがありません。',
  interval: '何か月ごとかを、1から12の整数で入れてください。',
  firstMonth: '最初の回が何月分かを選んでください。',
  firstDay: '最初の予定日を選んでください。',
};

function TitleAndAmount(props: {
  title: string;
  amount: string;
  change: (part: { title?: string; amount?: string }) => void;
  /** 前の立替を呼び出したとき。呼び出せない画面では `null`。 */
  recall: ((terms: TermsInput) => void) | null;
}) {
  const { title, amount, change, recall } = props;
  const [searching, setSearching] = useState(false);
  const area = useRef<HTMLDivElement>(null);
  const left = (event: FocusEvent) => {
    if (!area.current?.contains(event.relatedTarget)) setSearching(false);
  };
  return (
    <div ref={area} className="title-amount" onBlur={left}>
      <label>
        件名
        <input
          value={title}
          maxLength={100}
          autoComplete="off"
          onChange={(event) => {
            change({ title: event.target.value });
            setSearching(true);
          }}
        />
      </label>
      <label>
        金額（円）
        <input
          value={amount}
          inputMode="numeric"
          autoComplete="off"
          onFocus={() => setSearching(false)}
          onChange={(event) => change({ amount: event.target.value })}
        />
      </label>
      {recall && searching && title.trim() && (
        <Past
          title={title}
          pick={(terms) => {
            recall(terms);
            setSearching(false);
          }}
        />
      )}
    </div>
  );
}

/** 件名に合う、前の立替。 */
function Past({ title, pick }: { title: string; pick: (terms: TermsInput) => void }) {
  const wanted = useSettled(title, 200);
  const { remote } = useRemote<PastExpense[]>(`/api/expense/past?${new URLSearchParams({ title: wanted })}`);
  if (remote.state !== 'ready' || remote.content.length === 0) return null;
  return (
    <ul className="past" aria-label="前に登録した立替" aria-busy={remote.stale}>
      {remote.content.map(({ line, terms }) =>
        line.item.kind === 'expense' ? (
          <li key={line.item.record}>
            {/* 押したときに件名の欄から離れて、候補が消えるのを防ぐ。 */}
            <button type="button" onMouseDown={(event) => event.preventDefault()} onClick={() => pick(terms)}>
              <span className="between">
                <span>{line.item.title}</span>
                <b className="amount">{yen(line.item.amount)}</b>
              </span>
              <span className="note">
                {shortDay(line.day)}　{line.item.payer}が支払い・{terms.shares.length}人で{SPLITS[terms.split]}
              </span>
            </button>
          </li>
        ) : null,
      )}
    </ul>
  );
}

const ALL_SPLITS: Split[] = ['equal', 'amounts', 'ratio'];

export function Payer(props: {
  label?: string;
  members: Candidate[];
  payer: string;
  choose: (member: string) => void;
}) {
  const { label = '支払った人', members, payer, choose } = props;
  return (
    <div role="group" aria-labelledby="payer">
      <span id="payer" className="label">{label}</span>
      <div className="choices">
        {members.map(({ member, name }) => (
          <button key={member} type="button" aria-pressed={payer === member} onClick={() => choose(member)}>
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}

/** 負担の表に出す額。変える前と後の貸し借り、後の貸し借り、負担だけ、額なし。 */
type Columns = 'changes' | 'balances' | 'shares' | 'none';

/** 負担する人と分け方。`splits` が空なら、見るだけで変えられない。 */
export function Sharing(props: {
  members: Candidate[];
  fields: ExpenseFields;
  splits: Split[];
  columns: Columns;
  preview: ExpensePreview | undefined;
  settled: boolean;
  edit: (part: (now: ExpenseFields) => Partial<ExpenseFields>) => void;
  /** 表の読み方。 */
  children?: ReactNode;
}) {
  const { members, fields, splits, columns, preview, settled, edit, children } = props;
  const { terms: { split }, sharing, values } = fields;
  const locked = splits.length === 0;
  const fill = (method: Exclude<Split, 'equal'>, member: string, value: string) =>
    edit((now) => ({ values: { ...now.values, [method]: { ...now.values[method], [member]: value } } }));
  return (
    <div role="group" aria-labelledby="shares">
      <div className="between">
        <span id="shares" className="label">負担</span>
        {!locked && (
          <span role="group" aria-label="分け方" className="splits">
            {splits.map((method) => (
              <button
                key={method}
                type="button"
                aria-pressed={split === method}
                onClick={() => edit((now) => ({ terms: { ...now.terms, split: method } }))}
              >
                {SPLITS[method]}
              </button>
            ))}
          </span>
        )}
      </div>
      <Shares
        members={members}
        split={split}
        locked={locked}
        columns={columns}
        sharing={sharing}
        values={split === 'equal' ? {} : values[split]}
        preview={preview}
        settled={settled}
        toggle={(member) =>
          edit(({ sharing: now }) => ({
            sharing: now.includes(member) ? now.filter((one) => one !== member) : [...now, member],
          }))
        }
        fill={(member, value) => {
          if (split !== 'equal') fill(split, member, value);
        }}
      />
      {!locked && split === 'amounts' && preview?.rest && (
        <RestLine
          rest={preview.rest}
          nameOf={(member) => members.find((one) => one.member === member)?.name ?? ''}
          fill={(member, value) => fill('amounts', member, value)}
        />
      )}
      {children && <p className="note">{children}</p>}
    </div>
  );
}

function Shares(props: {
  members: Candidate[];
  split: Split;
  /** 負担する人と分け方を変えられない。 */
  locked: boolean;
  columns: Columns;
  sharing: string[];
  values: Record<string, string>;
  preview: ExpensePreview | undefined;
  settled: boolean;
  toggle: (member: string) => void;
  fill: (member: string, value: string) => void;
}) {
  const { members, split, locked, columns, sharing, values, preview, settled, toggle, fill } = props;
  const ratio = split === 'ratio' && !locked;
  const balances = columns === 'changes' || columns === 'balances';
  return (
    <table className={ratio ? 'shares wide' : 'shares'} aria-busy={!settled}>
      <thead>
        <tr>
          <th scope="col">負担する人</th>
          {ratio && <th scope="col">比率</th>}
          {columns !== 'none' && <th scope="col">負担<wbr />（円）</th>}
          {balances && <th scope="col">貸し借り<wbr />（円）</th>}
        </tr>
      </thead>
      <tbody>
        {members.map(({ member, name }) => {
          const chosen = sharing.includes(member);
          const row = preview?.rows?.find((one) => one.member === member);
          const rest = preview?.rest?.last === member ? digits(preview.rest.amount) : '';
          const field = (label: string, placeholder?: string) =>
            chosen && (
              <input
                aria-label={`${name}の${label}`}
                inputMode={split === 'ratio' ? 'decimal' : 'numeric'}
                autoComplete="off"
                placeholder={placeholder}
                value={values[member] ?? ''}
                onChange={(event) => fill(member, event.target.value)}
              />
            );
          return (
            <tr key={member}>
              <th scope="row">
                {locked ? (
                  name
                ) : (
                  <label>
                    <input type="checkbox" checked={chosen} onChange={() => toggle(member)} />
                    {name}
                  </label>
                )}
              </th>
              {ratio && <td>{field('比率')}</td>}
              {columns !== 'none' && (
                <td>{split === 'amounts' && !locked ? field('負担', rest) : chosen && (row ? digits(row.share) : '—')}</td>
              )}
              {balances && (
                <td className="amount">
                  {columns === 'changes' && row && <span className="before">{digits(row.before, true)}</span>}
                  {row ? digits(row.after, true) : '—'}
                </td>
              )}
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/** 総額と、決めた額の合計との差。 */
function RestLine(props: {
  rest: Rest;
  nameOf: (member: string) => string;
  fill: (member: string, value: string) => void;
}) {
  const { amount, last } = props.rest;
  const size = yen({ ...amount, sign: 'plus' });
  return (
    <div className="between rest">
      <b role="status">{amount.sign === 'minus' ? `${size}多い` : `残り ${size}`}</b>
      {last && (
        <button type="button" onClick={() => props.fill(last, amount.whole)}>
          {props.nameOf(last)}に{size}を入れる
        </button>
      )}
    </div>
  );
}

function Day(props: { day: string; today: string; change: ((day: string) => void) | null }) {
  const { day, today, change } = props;
  const [changing, setChanging] = useState(false);
  const future = day > today && <span className="note">（未来の日付です）</span>;
  if (changing && change) {
    return (
      <label>
        立替日
        <input type="date" value={day} onChange={(event) => change(event.target.value)} />
        {future}
      </label>
    );
  }
  return (
    <span className="day">
      立替日 {shortDay(day)}
      {day === today && '（今日）'}
      {future}
      {change && (
        <button type="button" className="plain" aria-label="立替日を変える" onClick={() => setChanging(true)}>
          変える
        </button>
      )}
    </span>
  );
}

export function Memo({ memo, change }: { memo: string; change: (memo: string) => void }) {
  const [writing, setWriting] = useState(memo !== '');
  // 一度出した欄は、中身を消しても、打っている途中で引っ込めない。
  if (!writing && memo !== '') setWriting(true);
  if (!writing && memo === '') {
    return <button type="button" className="plain" onClick={() => setWriting(true)}>メモを足す</button>;
  }
  return (
    <label>
      メモ
      <textarea rows={3} maxLength={1000} value={memo} onChange={(event) => change(event.target.value)} />
    </label>
  );
}
