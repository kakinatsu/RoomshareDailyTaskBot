import { useEffect } from 'react';
import type { Months, NewRule, RuleInput, RulePreview, RuleSaved, RuleToEnd } from './api-types.ts';
import { endingOf, type ExpenseFields, fieldsOf, NEW_RULE, termsOf, useEntry } from './entry.tsx';
import { Payer, PROBLEMS, Sharing } from './ExpensePage.tsx';
import { longDay, monthName, monthsName, yen } from './format.ts';
import { Loaded, useSettled } from './LedgerPage.tsx';
import { RuleView } from './RecurringView.tsx';
import { useLatest, useRemote } from './remote.ts';
import { Link } from './route.tsx';
import { Done, StageNotice, Submit, Unconfirmed } from './Stages.tsx';

interface RuleFields extends ExpenseFields {
  automatic: boolean;
  interval: string;
  firstMonth: string;
  firstDay: string;
}

function ruleFieldsOf({ terms, ...rule }: RuleInput): RuleFields {
  return { ...fieldsOf({ terms, memo: '', day: '' }), ...rule };
}

/** 定期支払いを足す画面。 */
export function NewRulePage() {
  const { entry, recorded, sent, start, edit, send, close } = useEntry<RuleFields, RuleSaved>(NEW_RULE);
  const { remote, reload } = useRemote<NewRule>(NEW_RULE_API, { moment: String(sent) });
  const latest = useLatest(remote);
  const empty = entry === null && recorded === null;
  useEffect(() => {
    if (latest) start(ruleFieldsOf(latest.input));
  }, [latest, empty, start]);

  const fields = entry?.fields;
  const input: RuleInput | null =
    fields && latest
      ? {
          automatic: fields.automatic,
          terms: termsOf(fields, latest.members),
          interval: fields.interval,
          firstMonth: fields.firstMonth,
          firstDay: fields.firstDay,
        }
      : null;
  if (recorded) {
    return (
      <Done title="定期支払いを足しました" posted={recorded.posted}>
        <RuleView rule={recorded.rule} />
        <button type="button" onClick={close}>続けて足す</button>
      </Done>
    );
  }
  return (
    <article className="detail">
      <h1>定期支払いを足す</h1>
      {!latest || !entry || !input ? (
        <Loaded remote={remote} reload={reload}>{() => null}</Loaded>
      ) : latest.members.length === 0 ? (
        <p>会計メンバーがいません。Discord で会計メンバーに参加してから使ってください。</p>
      ) : (
        <RuleForm
          latest={latest}
          fields={entry.fields}
          stage={entry.stage}
          input={input}
          sent={sent}
          edit={edit}
          confirm={(warned) =>
            void send(
              {
                path: '/api/recurring/new',
                body: { operation: entry.operation, membersVersion: latest.membersVersion, input, warned },
              },
              entry.stage,
            )
          }
          retry={(request) => void send(request, entry.stage)}
        />
      )}
    </article>
  );
}

const NEW_RULE_API = '/api/recurring/new';

type Entering = ReturnType<typeof useEntry<RuleFields, RuleSaved>>;

function RuleForm(props: {
  latest: NewRule;
  fields: RuleFields;
  stage: NonNullable<Entering['entry']>['stage'];
  input: RuleInput;
  sent: number;
  edit: Entering['edit'];
  confirm: (warned: boolean) => void;
  retry: Parameters<typeof Submit>[0]['retry'];
}) {
  const { latest, fields, stage, input, sent, edit, confirm, retry } = props;
  const { members } = latest;
  const { automatic, terms, interval, firstMonth, firstDay } = fields;
  const body = JSON.stringify(input);
  const calculation = useRemote<RulePreview>(`${NEW_RULE_API}/preview`, {
    moment: String(sent),
    body: useSettled(body, 150),
  });
  const calculated = calculation.remote.state === 'ready' ? calculation.remote : null;
  const preview = calculated?.content;
  const settled = calculated !== null && !calculated.stale && calculated.body === body;
  const change = (part: Partial<typeof terms>) => edit((now) => ({ terms: { ...now.terms, ...part } }));
  return (
    <form className="entry" onSubmit={(event) => event.preventDefault()}>
      <StageNotice stage={stage} verb="追加" />
      <fieldset disabled={stage.state !== 'editing'}>
        <div role="group" aria-labelledby="kind">
          <span id="kind" className="label">毎回の額</span>
          <div className="choices">
            <button
              type="button"
              aria-pressed={!automatic}
              onClick={() =>
                // 額が決まっていないので、一人ずつの金額では分けられない。
                edit((now) => ({
                  automatic: false,
                  terms: { ...now.terms, split: now.terms.split === 'amounts' ? 'equal' : now.terms.split },
                }))
              }
            >
              変わる
            </button>
            <button type="button" aria-pressed={automatic} onClick={() => edit(() => ({ automatic: true }))}>
              同じ
            </button>
          </div>
          <p className="note">
            {automatic
              ? '予定日の18時に、自動で登録します。'
              : '予定日の18時に、Discord で金額の入力をお願いします。'}
          </p>
        </div>
        <div className={automatic ? 'title-amount' : undefined}>
          <label>
            件名
            <input
              value={terms.title}
              maxLength={100}
              autoComplete="off"
              onChange={(event) => change({ title: event.target.value })}
            />
          </label>
          {automatic && (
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
        </div>
        <Payer label="支払う人" members={members} payer={terms.payer} choose={(payer) => change({ payer })} />
        <Sharing
          members={members}
          fields={fields}
          splits={automatic ? ['equal', 'amounts', 'ratio'] : ['equal', 'ratio']}
          columns={automatic ? 'shares' : 'none'}
          preview={preview?.expense}
          settled={settled}
          edit={edit}
        />
        <div className="schedule">
          <label>
            何か月ごと
            <input
              value={interval}
              inputMode="numeric"
              autoComplete="off"
              onChange={(event) => edit(() => ({ interval: event.target.value }))}
            />
          </label>
          <label>
            最初は何月分
            <input
              type="month"
              value={firstMonth}
              placeholder="2027-01"
              onChange={(event) => edit(() => ({ firstMonth: event.target.value }))}
            />
          </label>
          <label>
            その予定日
            <input
              type="date"
              value={firstDay}
              onChange={(event) => edit(() => ({ firstDay: event.target.value }))}
            />
          </label>
        </div>
        {preview && preview.planned.length > 0 && (
          <div role="status">
            <span className="label">予定</span>
            <ul>
              {preview.planned.map(({ months, day }) => (
                <li key={months.first} className="between">
                  <span>{monthsName(months)}</span>
                  <span>{longDay(day)}</span>
                </li>
              ))}
              <li className="note">この後も、同じ間隔で続きます。</li>
            </ul>
          </div>
        )}
        {preview?.late != null && (
          <div className="notice">
            <b>予定日を過ぎた回が、{preview.late}回分あります</b>
            <p>足すと、次の定時の処理で、まとめて{automatic ? '自動で登録します。' : '金額の入力をお願いします。'}</p>
          </div>
        )}
        {preview?.overlap && (
          <div className="notice">
            <b>「{terms.title.trim()}」という定期支払いが、もうあります</b>
            <p>{monthName(preview.overlap)}から重なります。足すと、両方で扱います。</p>
          </div>
        )}
      </fieldset>
      {calculation.remote.state === 'failed' && (
        <div className="failed" role="alert">
          <p>計算できませんでした。通信の状態を確かめてください。</p>
          <button type="button" onClick={calculation.reload}>もう一度計算する</button>
        </div>
      )}
      <p className="note">
        足した後で、ここで決めた内容は変えられません。変えたいときは、終了してから新しく足します。
        同じ費用をほかの定期支払いでも扱っているなら、月が重ならないようにしてください。
      </p>
      <Submit
        stage={stage}
        verb="足す"
        ready={settled && preview?.problem === null}
        problem={
          preview?.problem
            ? PROBLEMS[preview.problem]
            : preview?.late != null && `予定日を過ぎた${preview.late}回分も、まとめて扱います。`
        }
        confirm={() => confirm(preview?.late != null)}
        retry={retry}
      />
    </form>
  );
}

/** 定期支払い `rule` を終了する画面。 */
export function EndRulePage({ rule }: { rule: string }) {
  const { entry, recorded, sent, start, edit, send } = useEntry<{ last: string | null }, RuleSaved>(endingOf(rule));
  const chosen = entry?.fields.last ?? null;
  const { remote, reload } = useRemote<RuleToEnd>(
    `/api/recurring/end?${new URLSearchParams(chosen ? { rule, last: chosen } : { rule })}`,
    { moment: String(sent) },
  );
  const latest = useLatest(remote);
  const empty = entry === null && recorded === null;
  useEffect(() => {
    if (empty) start({ last: null });
  }, [empty, start]);
  if (recorded) {
    return (
      <Done title="終了しました" posted={recorded.posted}>
        <RuleView rule={recorded.rule} />
      </Done>
    );
  }
  if (entry && entry.stage.state !== 'editing' && (!latest || remote.state === 'missing')) {
    return (
      <Unconfirmed
        title="定期支払いを終了"
        verb="終了"
        stage={entry.stage}
        retry={(request) => void send(request, entry.stage)}
      />
    );
  }
  if (!latest || !entry || remote.state === 'missing') {
    return (
      <Loaded remote={remote} reload={reload} missing="この定期支払いは、もう終了しているか、見つかりません。">
        {() => null}
      </Loaded>
    );
  }
  const { stage, operation } = entry;
  const last = chosen ?? latest.last.first;
  const settled = remote.state === 'ready' && !remote.stale && latest.last.first === last;
  return (
    <article className="detail">
      <h1>{latest.title}を終了</h1>
      <form className="entry" onSubmit={(event) => event.preventDefault()}>
        <StageNotice stage={stage} verb="終了" />
        <fieldset disabled={stage.state !== 'editing'}>
          <label className="choose">
            最後にする回
            <select value={last} onChange={(event) => edit(() => ({ last: event.target.value }))}>
              {latest.choices.map((months) => (
                <option key={months.first} value={months.first}>
                  {fullName(months)}
                </option>
              ))}
            </select>
          </label>
          <div className="effects" aria-busy={!settled}>
            <p>
              {`${fullName(latest.last)}までは、いつもどおり扱います。それより後の回は、もう作りません。`}
            </p>
            {latest.waiting.length > 0 && (
              <p>
                {`${latest.waiting.map(fullName).join('・')}は、金額を待っています。終了すると登録できなくなり、請求なしにだけできます。`}
              </p>
            )}
            {latest.registered.length > 0 && (
              <>
                <p>それより後に、もう登録した立替があります。終了しても残ります。要らなければ取り消してください。</p>
                <ul>
                  {latest.registered.map(({ months, record, amount }) => (
                    <li key={record}>
                      <Link to={`/record?${new URLSearchParams({ id: record })}`} className="row">
                        <span>{fullName(months)}</span>
                        <b>{yen(amount)}</b>
                      </Link>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </div>
          <p className="note">
            終了は取り消せません。続けたくなったら、
            {latest.registered.length === 0 && `${fullName(latest.following)}から`}新しく足します。
          </p>
        </fieldset>
        <Submit
          stage={stage}
          verb="終了する"
          ready={settled}
          problem={null}
          confirm={() =>
            void send({ path: '/api/recurring/end', body: { operation, rule, last } }, stage)
          }
          retry={(request) => void send(request, stage)}
        />
      </form>
    </article>
  );
}

const fullName = (months: Months) => `${months.first.slice(0, 4)}年${monthsName(months)}`;
