import type { OccurrenceDetail, OccurrenceStatus, Planned, RuleDetail, Terms } from './api-types.ts';
import { type BillFields, BillForm, billVerb } from './BillForm.tsx';
import { billOf, endingOf, useEntry } from './entry.tsx';
import { everyMonths, longDay, monthsName, SPLITS, whoName, yen } from './format.ts';
import { Loaded } from './LedgerPage.tsx';
import { Fact, PastBars, RecordView } from './RecordView.tsx';
import { useLatest, useRemote } from './remote.ts';
import { Link } from './route.tsx';
import { Notice, Result, Unconfirmed } from './Stages.tsx';

/** 1回分の中身。立替があれば、その立替を出す。 */
export function OccurrenceView({ rule, month, settings }: { rule: string; month: string; settings: string }) {
  const { entry, recorded, sent, send, close, discard } = useEntry<BillFields>(billOf(rule, month));
  const { remote, reload } = useRemote<OccurrenceDetail>(
    `/api/recurring/occurrence?${new URLSearchParams({ rule, month })}`,
    { moment: String(sent) },
  );
  const latest = useLatest(remote);
  if (recorded) {
    return (
      <Result title={recorded.line.item.kind === 'skip' ? '請求なしにしました' : '登録しました'} recorded={recorded}>
        <button type="button" onClick={close}>この回を開く</button>
      </Result>
    );
  }
  if (entry && entry.stage.state !== 'editing' && !latest?.entry) {
    return (
      <Unconfirmed
        title={latest ? `${latest.title}（${monthsName(latest.months)}）` : '定期支払い'}
        verb={billVerb(entry.fields)}
        stage={entry.stage}
        retry={(request) => void send(request, entry.stage)}
      />
    );
  }
  if (!latest) return <Loaded remote={remote} reload={reload}>{() => null}</Loaded>;
  return (
    <div className="detail">
      {!latest.entry && entry?.touched && (
        <Notice title="この回は、入力している間に変わりました">
          下が今の状態です。打った内容は、記録していません。
          <span className="actions">
            <button type="button" onClick={discard}>分かりました</button>
          </span>
        </Notice>
      )}
      {latest.status.kind === 'registered' ? (
        <RecordView id={latest.status.record} />
      ) : (
        <Unregistered occurrence={latest} rule={rule} month={month} />
      )}
      <Link to={settings}>{latest.title}の設定を見る</Link>
    </div>
  );
}

function Unregistered(props: { occurrence: OccurrenceDetail; rule: string; month: string }) {
  const { occurrence, rule, month } = props;
  const { title, months, day, status, terms, skip, cancelled, occurrences, entry } = occurrence;
  return (
    <article className="detail">
      <div>
        <h1>
          {title}（{monthsName(months)}）
        </h1>
        <p>{explain(status)}</p>
      </div>
      {entry && <BillForm rule={rule} month={month} fixed={terms.automatic} scheduled={status.kind === 'scheduled'} latest={entry} />}
      <dl className="facts">
        <Fact name="予定日">{longDay(day)}</Fact>
        <TermFacts terms={terms} />
        {status.kind === 'noCharge' && skip && (
          <Fact name="請求なしにした人">
            {whoName(skip.actor)}（{longDay(skip.at.day)} {skip.at.time}）
          </Fact>
        )}
        {cancelled && (
          <Fact name="前の立替">
            <Link to={`/record?${new URLSearchParams({ id: cancelled })}`}>取り消した立替を見る</Link>
          </Fact>
        )}
      </dl>
      {occurrences.length > 0 && <PastBars occurrences={occurrences} />}
    </article>
  );
}

function explain(status: OccurrenceStatus): string {
  switch (status.kind) {
    case 'scheduled':
      return status.automatic ? '予定日に、自動で登録します。' : '予定日に、金額の入力をお願いします。';
    case 'waiting':
      return '金額を待っています。';
    case 'registered':
      return '登録済みです。';
    case 'noCharge':
      return '請求なしにしました。';
    case 'cancelled':
      return '立替を取り消しました。';
    case 'closed':
      return '立替がないまま、この定期支払いを終了しました。';
  }
}

export function RuleView({ rule }: { rule: string }) {
  const { remote, reload } = useRemote<RuleDetail>(`/api/recurring/rule?${new URLSearchParams({ rule })}`);
  return (
    <Loaded remote={remote} reload={reload}>
      {({ number, title, terms, interval, first, next, ending, occurrences }) => (
        <article className="detail">
          <h1>{title}</h1>
          {terms.amount && <p className="total">{yen(terms.amount)}</p>}
          <dl className="facts">
            <Fact name="番号">{number}</Fact>
            <Fact name="登録のしかた">
              {everyMonths(interval)}・{terms.automatic ? '自動で登録' : '金額を入れて登録'}
            </Fact>
            <TermFacts terms={terms} />
            <Fact name="最初の回">{planned(first)}</Fact>
            {next && <Fact name="次の予定">{planned(next)}</Fact>}
            {ending && <Fact name="終了">{monthsName(ending)}で終わり（{ending.first.slice(0, 4)}年）</Fact>}
          </dl>
          {!ending && <Link to={endingOf(rule)} className="button">終了する</Link>}
          {occurrences.length > 0 && <PastBars occurrences={occurrences} />}
        </article>
      )}
    </Loaded>
  );
}

const planned = ({ months, day }: Planned) => `${monthsName(months)}（${longDay(day)}）`;

function TermFacts({ terms }: { terms: Terms }) {
  return (
    <>
      <Fact name="支払う人">{terms.payer}</Fact>
      <Fact name={`負担（${SPLITS[terms.split]}）`}>
        {terms.shares.map(({ name, amount, ratio }) => (
          <div key={name}>{[name, amount ? yen(amount) : ratio].filter(Boolean).join('　')}</div>
        ))}
      </Fact>
      {terms.memo && <Fact name="メモ">{terms.memo}</Fact>}
    </>
  );
}
