import type { Cell, LastTime, OccurrenceStatus, RecurringRow, RecurringTable } from './api-types.ts';
import { billOf, NEW_RULE, useSent } from './entry.tsx';
import { digits, everyMonths, monthName, monthsName, shortDay, yen } from './format.ts';
import { Loaded } from './LedgerPage.tsx';
import { OccurrenceView, RuleView } from './RecurringView.tsx';
import { EndRulePage, NewRulePage } from './RulePages.tsx';
import { useRemote } from './remote.ts';
import { Link } from './route.tsx';
import { TwoPane } from './TwoPane.tsx';

/** 定期支払いの画面のアドレス。 */
const address = (parts: Record<string, string>) => `/recurring?${new URLSearchParams(parts)}`;

export function RecurringPage({ url }: { url: URL }) {
  const month = url.searchParams.get('month');
  const rule = url.searchParams.get('rule');
  const of = url.searchParams.get('of');
  const { remote, reload } = useRemote<RecurringTable>(
    `/api/recurring${month ? `?${new URLSearchParams({ month })}` : ''}`,
    { moment: String(useSent()) },
  );
  const base: Record<string, string> = month ? { month } : {};
  const back = { to: month ? address(base) : '/recurring', name: '定期支払いへ戻る' };
  return (
    <TwoPane
      opened={rule || url.pathname !== '/recurring' ? url.pathname + url.search : null}
      back={url.pathname === '/recurring/end' && rule ? { to: address({ rule }), name: '設定へ戻る' } : back}
      detail={
        url.pathname === NEW_RULE ? (
          <NewRulePage />
        ) : !rule ? null : url.pathname === '/recurring/end' ? (
          <EndRulePage key={rule} rule={rule} />
        ) : of ? (
          <OccurrenceView key={billOf(rule, of)} rule={rule} month={of} settings={address({ ...base, rule })} />
        ) : (
          <RuleView rule={rule} />
        )
      }
    >
      <div className="heading">
        <h1>定期支払い</h1>
        <Link to={NEW_RULE} className="primary add" current={url.pathname === NEW_RULE}>定期支払いを足す</Link>
      </div>
      <Loaded remote={remote} reload={reload}>
        {(table) => <Bills table={table} opened={{ rule, of }} />}
      </Loaded>
    </TwoPane>
  );
}

type Opened = { rule: string | null; of: string | null };

function Bills({ table, opened }: { table: RecurringTable; opened: Opened }) {
  const { month, previous, next, columns, rows } = table;
  const shown = columns.findIndex((column) => column.month === month);
  const total = columns[shown]?.total;
  if (rows.length === 0 && opened.rule === null) {
    return (
      <>
        <MonthLinks month={month} previous={previous} next={next} />
        <p className="note">この時期の定期支払いはありません。</p>
      </>
    );
  }
  return (
    <>
      <MonthLinks month={month} previous={previous} next={next} />
      <div className="scroll">
        <table className="bills">
          <thead>
            <tr>
              <th scope="col">費目（円）</th>
              {columns.map((column, at) => (
                <th key={column.month} scope="col" className={at === shown ? 'shown' : undefined}>
                  {monthsName({ first: column.month, last: column.month })}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.rule}>
                <th scope="row">
                  <Link to={address({ month, rule: row.rule })} current={opened.rule === row.rule && !opened.of}>
                    {row.title}
                  </Link>
                  <span className="note">
                    {everyMonths(row.interval)}・{row.payer}
                  </span>
                </th>
                {row.cells.map((cell, at) => (
                  <td key={columns[at]?.month} className={at === shown ? 'shown' : undefined}>
                    {cell && <CellView cell={cell} rule={row.rule} month={month} opened={opened} />}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr>
              <th scope="row">合計</th>
              {columns.map((column, at) => (
                <td key={column.month} className={at === shown ? 'shown' : undefined}>
                  {column.total.sign !== 'zero' && digits(column.total)}
                </td>
              ))}
            </tr>
          </tfoot>
        </table>
      </div>
      <div className="one-month">
        <ul>
          {rows.map((row) => (
            <li key={row.rule}>
              <OneMonthRow row={row} cell={row.cells[shown] ?? null} month={month} />
            </li>
          ))}
        </ul>
        {total && (
          <p className="sum row">
            <span>登録した立替の合計</span>
            <b>{yen(total)}</b>
          </p>
        )}
      </div>
    </>
  );
}

function MonthLinks({ month, previous, next }: Pick<RecurringTable, 'month' | 'previous' | 'next'>) {
  return (
    <div className="months">
      {previous ? <Link to={address({ month: previous })}>前の月</Link> : <span />}
      <h2>{monthName(month)}</h2>
      {next ? <Link to={address({ month: next })}>次の月</Link> : <span />}
    </div>
  );
}

function CellView(props: { cell: Cell; rule: string; month: string; opened: Opened }) {
  const { cell, rule, month, opened } = props;
  const of = cell.months.first;
  if (!cell.starts) return <span className="quiet">{together(cell)}</span>;
  return (
    <Link
      to={address({ month, rule, of })}
      current={opened.rule === rule && opened.of === of}
      className={styleOf(cell.status)}
    >
      {cell.status.kind === 'registered' ? digits(cell.status.amount) : statusText(cell.status)}
    </Link>
  );
}

/** 狭い画面で、1つの月だけを出すときの1行。 */
function OneMonthRow({ row, cell, month }: { row: RecurringRow; cell: Cell | null; month: string }) {
  const to = address(cell ? { month, rule: row.rule, of: cell.months.first } : { month, rule: row.rule });
  const title = row.interval > 1 && cell ? `${row.title}（${monthsName(cell.months)}）` : row.title;
  return (
    <Link to={to} className="row">
      <span className="what">
        <span className="title">{title}</span>
        <span className="note">{row.last ? lastText(row.last) : everyMonths(row.interval)}</span>
      </span>
      {cell ? (
        <OneMonthCell cell={cell} />
      ) : (
        <span className="quiet">この月はなし</span>
      )}
    </Link>
  );
}

function OneMonthCell({ cell }: { cell: Cell }) {
  // 前の月から続く回の額は、この月の合計に入らないので、そうと分かるように出す。
  return cell.status.kind === 'registered' && !cell.starts ? (
    <span className="quiet">
      {together(cell)}に{yen(cell.status.amount)}
    </span>
  ) : (
    <span className={styleOf(cell.status)}>{statusText(cell.status)}</span>
  );
}

const lastText = ({ months, amount, same }: LastTime) =>
  same ? `${monthsName(months)}と同じ` : `${monthsName(months)}は${yen(amount)}`;

/** 何か月分かをまとめた回が、前の月から続いていること。 */
const together = ({ months }: Cell) =>
  `${monthsName({ first: months.first, last: months.first }).replace('分', '')}と一緒`;

function styleOf(status: OccurrenceStatus): string {
  if (status.kind === 'waiting') return 'due';
  return status.kind === 'registered' ? 'amount' : 'quiet';
}

function statusText(status: OccurrenceStatus): string {
  switch (status.kind) {
    case 'scheduled':
      return `${shortDay(status.day)}に${status.automatic ? '自動' : '入力'}`;
    case 'waiting':
      return '金額待ち';
    case 'registered':
      return yen(status.amount);
    case 'noCharge':
      return '請求なし';
    case 'cancelled':
      return '取消済み';
    case 'closed':
      return '登録なし';
  }
}
