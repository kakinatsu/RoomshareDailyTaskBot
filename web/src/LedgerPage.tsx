import { type ReactNode, useDeferredValue, useEffect, useState } from 'react';
import type { Balance, Ledger, Line, LineItem, Months, WaitingBill } from './api-types.ts';
import { CancelPage } from './CancelPage.tsx';
import { NEW_EXPENSE, useSent } from './entry.tsx';
import { itemTitle, monthName, monthsName, shortDay, whoName, yen } from './format.ts';
import { CorrectionPage, ExpensePage } from './ExpensePage.tsx';
import { RecordView } from './RecordView.tsx';
import { type Remote, useRemote } from './remote.ts';
import { Link } from './route.tsx';
import { SettlementView } from './SettlementView.tsx';
import { TwoPane } from './TwoPane.tsx';

const EMPTY = { title: '', kind: '', payer: '', from: '', to: '' };
type Conditions = typeof EMPTY;

const KINDS = [
  ['', 'すべて'],
  ['recurring', '定期支払い'],
  ['other', 'ほかの立替'],
  ['settlement', '精算と調整'],
] as const;

export function LedgerPage({ url }: { url: URL }) {
  const [conditions, setConditions] = useState(EMPTY);
  const [filtering, setFiltering] = useState(false);
  // 打っている間は、前の結果を出したまま、落ち着いた内容で読む。
  const query = useSettled(new URLSearchParams(conditions).toString(), 200);
  const { remote, reload } = useRemote<Ledger>(`/api/ledger?${query}`, { moment: String(useSent()) });
  const id = url.searchParams.get('id');
  const entering = url.pathname === NEW_EXPENSE;
  const changing = url.pathname.startsWith('/expense/') && !entering;
  const opened = entering || (url.pathname !== '/' && id !== null) ? url.pathname + url.search : null;
  const change = (part: Partial<Conditions>) => setConditions((now) => ({ ...now, ...part }));
  const narrowed = [conditions.kind, conditions.payer, conditions.from, conditions.to].some(Boolean);
  const [members, setMembers] = useState<Balance[]>([]);
  useEffect(() => {
    if (remote.state === 'ready') setMembers(remote.content.balances);
  }, [remote]);

  return (
    <TwoPane
      opened={opened}
      back={changing ? { to: recordLink(id ?? ''), name: '立替へ戻る' } : { to: '/', name: '台帳へ戻る' }}
      detail={entering ? <ExpensePage /> : id && <Detail path={url.pathname} id={id} />}
    >
      <header className="heading">
        <h1>台帳</h1>
        <Link to={NEW_EXPENSE} className="primary add" current={entering}>
          立替を登録
        </Link>
      </header>
      <div className="search">
        <label>
          件名でさがす
          <input
            type="search"
            placeholder="例：電気代"
            value={conditions.title}
            onChange={(event) => change({ title: event.target.value })}
          />
        </label>
        <button type="button" aria-expanded={filtering} onClick={() => setFiltering(!filtering)}>
          絞り込む{narrowed && '（指定あり）'}
        </button>
      </div>
      {filtering && <Filters conditions={conditions} members={members} change={change} />}
      {(conditions.title || narrowed) && (
        <button type="button" className="plain" onClick={() => setConditions(EMPTY)}>
          さがすのをやめる
        </button>
      )}
      <Loaded remote={remote} reload={reload}>
        {(ledger) => <LedgerList ledger={ledger} opened={id} />}
      </Loaded>
    </TwoPane>
  );
}

function Detail({ path, id }: { path: string; id: string }) {
  switch (path) {
    case '/settlement':
      return <SettlementView id={id} />;
    case '/expense/correct':
      return <CorrectionPage id={id} />;
    case '/expense/cancel':
      return <CancelPage id={id} />;
    default:
      return <RecordView id={id} />;
  }
}

/** `delay` ミリ秒の間、変わらなかった値。 */
export function useSettled(value: string, delay: number): string {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return useDeferredValue(settled);
}

function Filters(props: {
  conditions: Conditions;
  members: Balance[];
  change: (part: Partial<Conditions>) => void;
}) {
  const { conditions, members, change } = props;
  // 停止中の人は、候補の最後に置く。
  const payers = [...members.filter(({ active }) => active), ...members.filter(({ active }) => !active)];
  return (
    <div className="filters">
      <label>
        種類
        <select value={conditions.kind} onChange={(event) => change({ kind: event.target.value })}>
          {KINDS.map(([value, name]) => (
            <option key={value} value={value}>
              {name}
            </option>
          ))}
        </select>
      </label>
      <label>
        支払った人
        <select value={conditions.payer} onChange={(event) => change({ payer: event.target.value })}>
          <option value="">全員</option>
          {payers.map(({ member, name }) => (
            <option key={member} value={member}>
              {name}
            </option>
          ))}
        </select>
      </label>
      <label>
        いつから
        <input type="date" value={conditions.from} onChange={(event) => change({ from: event.target.value })} />
      </label>
      <label>
        いつまで
        <input type="date" value={conditions.to} onChange={(event) => change({ to: event.target.value })} />
      </label>
    </div>
  );
}

/** 読み込み中と失敗の案内を挟んで、読めた内容を出す。 */
export function Loaded<T>(props: {
  remote: Remote<T>;
  reload: () => void;
  /** 見つからなかったときの案内。 */
  missing?: string;
  children: (content: T) => ReactNode;
}) {
  const { remote, reload, missing = 'この記録は見つかりませんでした。', children } = props;
  switch (remote.state) {
    case 'loading':
      return <p role="status">読んでいます…</p>;
    case 'missing':
      return <p>{missing}</p>;
    case 'unreadable':
      return <p role="status">この条件では出せません。日付や月を確かめてください。</p>;
    case 'failed':
      return (
        <div className="failed" role="alert">
          <p>読み込めませんでした。通信の状態を確かめて、もう一度試してください。</p>
          <button type="button" onClick={reload}>
            もう一度読む
          </button>
        </div>
      );
    case 'ready':
      return <div aria-busy={remote.stale}>{children(remote.content)}</div>;
  }
}

function LedgerList({ ledger, opened }: { ledger: Ledger; opened: string | null }) {
  const { balances, waiting, months, found } = ledger;
  return (
    <>
      {!found && <Waiting bills={waiting} />}
      {!found && <Balances balances={balances} />}
      {found && (
        <p className="found" role="status">
          見つかった立替 <b>{found.count}件</b>　合計 <b>{yen(found.total)}</b>
        </p>
      )}
      {months.length === 0 && <p className="note">{found ? '当てはまる記録はありません。' : 'まだ記録はありません。'}</p>}
      {months.map(({ month, total, rows }) => (
        <section key={month} className="month">
          <header>
            <h2>{monthName(month)}</h2>
            {total && (
              <span>
                登録した立替 <b>{yen(total)}</b>
              </span>
            )}
          </header>
          <ul>
            {rows.map((line) => (
              <li key={keyOf(line.item)}>
                <LedgerRow line={line} opened={opened} />
              </li>
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}

function Waiting({ bills }: { bills: WaitingBill[] }) {
  if (bills.length === 0) return null;
  return (
    <section className="waiting">
      <h2>金額待ちの定期支払い</h2>
      <ul>
        {bills.map(({ rule, title, months }) => (
          <li key={`${rule} ${months.first}`}>
            <Link to={occurrenceLink(rule, months)}>
              {title}（{monthsName(months)}）
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function Balances({ balances }: { balances: Balance[] }) {
  if (balances.length === 0) return null;
  return (
    <section className="balances" aria-label="今の貸し借り">
      <h2>貸し借り</h2>
      <dl>
        {balances.map(({ member, name, amount }) => (
          <div key={member}>
            <dt>
              {name}
            </dt>
            <dd>{yen(amount, true)}</dd>
          </div>
        ))}
      </dl>
      <p className="note">＋は受け取る額、−は払う額です。</p>
    </section>
  );
}

function keyOf(item: LineItem): string {
  switch (item.kind) {
    case 'expense':
    case 'adjustment':
      return item.record;
    case 'settlement':
      return item.settlement;
    case 'skip':
      return `${item.rule} ${item.months.first} ${item.at.day} ${item.at.time}`;
  }
}

/** 1行。`mark` は、行の先頭に添える言葉。 */
export function LedgerRow({ line, opened, mark }: { line: Line; opened?: string | null; mark?: string }) {
  const { item } = line;
  const cancelled = (item.kind === 'expense' || item.kind === 'adjustment') && item.cancelled;
  const content = (
    <>
      <span className="what">
        <span className="title">{itemTitle(item)}</span>
        <span className="note">
          {[mark, shortDay(line.day), about(item), cancelled && '取消済み'].filter(Boolean).join('　')}
        </span>
      </span>
      <span className="amount">{amountOf(item)}</span>
    </>
  );
  const to = linkOf(item);
  const id = keyOf(item);
  return (
    <Link to={to} current={id === opened} className={cancelled ? 'row cancelled' : 'row'}>
      {content}
    </Link>
  );
}

const recordLink = (record: string) => `/record?${new URLSearchParams({ id: record })}`;

export function linkOf(item: LineItem): string {
  switch (item.kind) {
    case 'expense':
    case 'adjustment':
      return recordLink(item.record);
    case 'settlement':
      return `/settlement?${new URLSearchParams({ id: item.settlement })}`;
    case 'skip':
      return occurrenceLink(item.rule, item.months);
  }
}

/** 定期支払いの表で、その回を開くアドレス。 */
export const occurrenceLink = (rule: string, { first }: Months) =>
  `/recurring?${new URLSearchParams({ month: first, rule, of: first })}`;

function about(item: LineItem): string {
  switch (item.kind) {
    case 'expense':
      return `${item.payer}が支払い${item.months ? '・定期' : ''}`;
    case 'adjustment':
      return `${item.lowered} → ${item.raised}`;
    case 'settlement': {
      const [only, ...rest] = item.transfers;
      if (!only) return '送る額なし';
      return rest.length === 0 ? `${only.from} → ${only.to}` : `送金${item.transfers.length}件`;
    }
    case 'skip':
      return `${item.at.time}に${whoName(item.actor)}が操作`;
  }
}

function amountOf(item: LineItem): string {
  switch (item.kind) {
    case 'expense':
    case 'adjustment':
      return yen(item.amount);
    case 'settlement': {
      const [only, ...rest] = item.transfers;
      return only && rest.length === 0 ? yen(only.amount) : '';
    }
    case 'skip':
      return '請求なし';
  }
}
