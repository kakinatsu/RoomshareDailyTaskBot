import { Fragment } from 'react';
import type { Change, Content, RecordDetail, SettlementState, Step } from './api-types.ts';
import { itemTitle, longDay, monthsName, reasonText, SPLITS, whoName, yen } from './format.ts';
import { linkOf, Loaded } from './LedgerPage.tsx';
import { useRemote } from './remote.ts';
import { Link } from './route.tsx';

export function RecordView({ id }: { id: string }) {
  const { remote, reload } = useRemote<RecordDetail>(`/api/record?${new URLSearchParams({ id })}`);
  return (
    <Loaded remote={remote} reload={reload}>
      {(record) => <Detail id={id} record={record} />}
    </Loaded>
  );
}

function Detail({ id, record }: { id: string; record: RecordDetail }) {
  const { content, cancelled, standing, steps, occurrences } = record;
  return (
    <article className="detail">
      <h1>{titleOf(content)}</h1>
      {cancelled && <p className="badge">取消済み</p>}
      <p className={cancelled ? 'total cancelled' : 'total'}>{yen(content.amount)}</p>
      <dl className="facts">
        {content.kind === 'expense' ? (
          <>
            <Fact name="支払った人">{content.payer}</Fact>
            <Fact name={`負担（${SPLITS[content.split]}）`}>
              {content.shares.map(({ name, amount }) => (
                <div key={name}>
                  {name}　{yen(amount)}
                </div>
              ))}
            </Fact>
            <Fact name="立替日">{longDay(record.day)}</Fact>
            {content.memo && <Fact name="メモ">{content.memo}</Fact>}
          </>
        ) : (
          <>
            <Fact name="貸し借りが増える人">{content.raised}</Fact>
            <Fact name="貸し借りが減る人">{content.lowered}</Fact>
            <Fact name="理由">{content.reason}</Fact>
            <Fact name="登録した日">{longDay(record.day)}</Fact>
            {content.reference && content.reference.item.kind !== 'skip' && (
              <Fact name="もとの記録">
                <Link to={linkOf(content.reference.item)}>
                  {itemTitle(content.reference.item)}（{longDay(content.reference.day)}）
                </Link>
              </Fact>
            )}
          </>
        )}
        {!(cancelled && standing.kind === 'open') && (
          <Fact name="精算">
            <Standing standing={standing} />
          </Fact>
        )}
      </dl>
      {occurrences.length > 1 && (
        <section>
          <h2>これまでの回</h2>
          <ul className="bars">
            {occurrences.map((past) => (
              <li key={past.record}>
                <Link to={`/record?${new URLSearchParams({ id: past.record })}`} current={past.record === id}>
                  <span>
                    {past.months.first.slice(0, 4)}年{monthsName(past.months)}
                  </span>
                  <span className="bar" aria-hidden="true">
                    <span style={{ width: `${past.percent}%` }} />
                  </span>
                  <span className="amount">{yen(past.amount)}</span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      )}
      <section>
        <h2>この記録の変更</h2>
        <ol className="steps">
          {steps.map((step, index) => (
            <li key={index}>
              <StepView step={step} />
            </li>
          ))}
        </ol>
      </section>
    </article>
  );
}

const titleOf = (content: Content) =>
  content.kind === 'adjustment'
    ? '残高調整'
    : content.months
      ? `${content.title}（${monthsName(content.months)}）`
      : content.title;

export function Fact({ name, children }: { name: string; children: React.ReactNode }) {
  return (
    <>
      <dt>{name}</dt>
      <dd>{children}</dd>
    </>
  );
}

function Standing({ standing }: { standing: SettlementState }) {
  if (standing.kind === 'open') return 'まだ';
  return (
    <>
      <Link to={`/settlement?${new URLSearchParams({ id: standing.settlement })}`}>{longDay(standing.day)}の精算</Link>
      {standing.kind === 'settled' ? 'に入りました' : 'に入った後で額が変わりました。差額は次の精算に入ります。'}
    </>
  );
}

const ACTIONS = { registered: '登録', corrected: '訂正', cancelled: '取消' };

function StepView({ step }: { step: Step }) {
  const { at, actor, action, reason, changes } = step;
  return (
    <>
      <p className="note">
        {longDay(at.day)} {at.time}　{whoName(actor)}
      </p>
      <p>
        <b>{ACTIONS[action]}</b>
      </p>
      {action === 'corrected' && changes.length > 0 && (
        <dl className="changes">
          {changes.map((change) => {
            const { name, before, after } = describe(change);
            return (
              <Fragment key={name}>
                <dt>{name}</dt>
                <dd>
                  {before} → {after}
                </dd>
              </Fragment>
            );
          })}
        </dl>
      )}
      {reason && <p>理由：{reasonText(reason)}</p>}
    </>
  );
}

function describe(change: Change): { name: string; before: string; after: string } {
  const words = (name: string, { before, after }: { before: string; after: string }) => ({
    name,
    before: before || 'なし',
    after: after || 'なし',
  });
  switch (change.field) {
    case 'title':
      return words('件名', change);
    case 'amount':
      return { name: '金額', before: yen(change.before), after: yen(change.after) };
    case 'payer':
      return words('支払った人', change);
    case 'split':
      return { name: '分け方', before: SPLITS[change.before], after: SPLITS[change.after] };
    case 'share':
      return { name: `${change.name}の負担`, before: yen(change.before), after: yen(change.after) };
    case 'day':
      return { name: '立替日', before: longDay(change.before), after: longDay(change.after) };
    case 'memo':
      return words('メモ', change);
    case 'raised':
      return words('増える人', change);
    case 'lowered':
      return words('減る人', change);
    case 'adjustmentReason':
      return words('調整の理由', change);
  }
}
