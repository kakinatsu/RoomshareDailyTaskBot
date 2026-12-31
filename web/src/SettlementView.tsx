import type { Action, SettlementDetail } from './api-types.ts';
import { longDay, whoName, yen } from './format.ts';
import { Balances, LedgerRow, Loaded } from './LedgerPage.tsx';
import { useRemote } from './remote.ts';

const MARKS: Record<Action, string> = { registered: '', corrected: '訂正', cancelled: '取消' };

export function SettlementView({ id }: { id: string }) {
  const { remote, reload } = useRemote<SettlementDetail>(`/api/settlement?${new URLSearchParams({ id })}`);
  return (
    <Loaded remote={remote} reload={reload}>
      {({ at, actor, transfers, balances, included }) => (
        <article className="detail">
          <h1>精算（{longDay(at.day)}）</h1>
          <p className="note">
            {at.time} に{whoName(actor)}が確定
          </p>
          <section>
            <h2>送る額</h2>
            {transfers.length === 0 && <p>ありません</p>}
            <ul className="transfers">
              {transfers.map(({ from, to, amount }) => (
                <li key={`${from} ${to}`}>
                  <span>
                    {from} → {to}
                  </span>
                  <b>{yen(amount)}</b>
                </li>
              ))}
            </ul>
          </section>
          <Balances balances={balances} />
          <section className="month">
            <h2>精算に入った記録（{included.length}件）</h2>
            <ul>
              {included.map(({ action, line }, index) => (
                <li key={index}>
                  <LedgerRow line={line} mark={MARKS[action]} />
                </li>
              ))}
            </ul>
          </section>
        </article>
      )}
    </Loaded>
  );
}
