import { type FocusEvent, type ReactNode, useContext, useEffect, useRef, useState } from 'react';
import type {
  Candidate,
  ExpenseInput,
  ExpensePreview,
  InputProblem,
  NewExpense,
  NotRecorded,
  PastExpense,
  Recorded,
  RegisterExpense,
  Rest,
  Split,
  TermsInput,
} from './api-types.ts';
import { digits, shortDay, SPLITS, yen } from './format.ts';
import { Balances, LedgerRow, Loaded, useSettled } from './LedgerPage.tsx';
import { newOperation, register } from './register.ts';
import { Login, useRemote } from './remote.ts';

/** 立替を登録する画面。 */
export function ExpensePage({ onRecorded }: { onRecorded: () => void }) {
  const { remote, reload } = useRemote<NewExpense>('/api/expense/new');
  // 読み直しに失敗しても、入力の途中の画面は閉じない。
  const [start, setStart] = useState<NewExpense | null>(null);
  useEffect(() => {
    if (remote.state === 'ready') setStart(remote.content);
  }, [remote]);
  const [round, setRound] = useState(0);
  const [recorded, setRecorded] = useState<Recorded | null>(null);
  if (recorded) {
    const again = () => {
      setRecorded(null);
      setRound(round + 1);
    };
    return <Result recorded={recorded} again={again} />;
  }
  return (
    <article className="detail">
      <h1>立替を登録</h1>
      {start ? (
        <Form
          key={round}
          start={start}
          reload={reload}
          done={(result) => {
            setRecorded(result);
            onRecorded();
          }}
        />
      ) : (
        <Loaded remote={remote} reload={reload}>{() => null}</Loaded>
      )}
    </article>
  );
}

/** 金額と比率で分けるときに、一人ずつ打った値。分け方を変えて戻しても残す。 */
type Values = Record<Exclude<Split, 'equal'>, Record<string, string>>;

const valuesOf = ({ split, shares }: TermsInput, before: Values): Values =>
  split === 'equal'
    ? before
    : { ...before, [split]: Object.fromEntries(shares.map(({ member, value }) => [member, value])) };

type Stage =
  | { state: 'editing'; refused: NotRecorded | null }
  | { state: 'sending' }
  /** 送ったが、登録できたか分からない。確かめるときは、同じ要求を送り直す。 */
  | { state: 'unknown'; request: RegisterExpense };

function Form(props: { start: NewExpense; reload: () => void; done: (result: Recorded) => void }) {
  const { start, reload, done } = props;
  const { expired } = useContext(Login);
  const [first] = useState(start.input);
  const [terms, setTerms] = useState<Omit<TermsInput, 'shares'>>(first.terms);
  const [sharing, setSharing] = useState(first.terms.shares.map(({ member }) => member));
  const [values, setValues] = useState(valuesOf(first.terms, { ratio: {}, amounts: {} }));
  const [day, setDay] = useState(first.day);
  const [memo, setMemo] = useState(first.memo);
  const [stage, setStage] = useState<Stage>({ state: 'editing', refused: null });
  const operation = useRef(newOperation());

  const { split } = terms;
  const input: ExpenseInput = {
    terms: {
      ...terms,
      shares: start.members
        .filter(({ member }) => sharing.includes(member))
        .map(({ member }) => ({ member, value: split === 'equal' ? '' : (values[split][member] ?? '') })),
    },
    day,
    memo,
  };
  const body = JSON.stringify(input);
  const calculation = useRemote<ExpensePreview>('/api/expense/preview', { body: useSettled(body, 150) });
  const calculated = calculation.remote.state === 'ready' ? calculation.remote : null;
  const preview = calculated?.content;
  /** 今の入力について計算した結果が、出ているか。 */
  const settled = calculated !== null && !calculated.stale && calculated.body === body;

  const change = (part: Partial<typeof terms>) => setTerms((now) => ({ ...now, ...part }));
  const recall = (past: TermsInput) => {
    const { shares, ...rest } = past;
    setTerms(rest);
    setSharing(shares.map(({ member }) => member));
    setValues((now) => valuesOf(past, now));
  };

  const send = async (request: RegisterExpense) => {
    const before = stage;
    setStage({ state: 'sending' });
    const outcome = await register(request, fetch);
    switch (outcome.state) {
      case 'recorded':
        done(outcome.result);
        return;
      case 'refused':
        operation.current = newOperation();
        setStage({ state: 'editing', refused: outcome.reason });
        reload();
        calculation.reload();
        return;
      case 'loggedOut':
        setStage(before);
        expired();
        return;
      case 'unknown':
        setStage({ state: 'unknown', request });
    }
  };

  const nameOf = (member: string) => start.members.find((one) => one.member === member)?.name ?? '';

  return (
    <form
      className="entry"
      onSubmit={(event) => {
        event.preventDefault();
        if (stage.state !== 'editing' || !settled || preview?.problem !== null) return;
        void send({ operation: operation.current, membersVersion: start.membersVersion, input });
      }}
    >
      {stage.state === 'editing' && stage.refused && (
        <Notice title="まだ登録していません">{REFUSALS[stage.refused]}</Notice>
      )}
      {stage.state === 'unknown' && (
        <Notice title="登録できたか分かりません">
          通信が切れたか、サーバーが応えませんでした。何度確かめても、登録は1件だけです。
        </Notice>
      )}
      <fieldset disabled={stage.state !== 'editing'}>
        <TitleAndAmount title={terms.title} amount={terms.amount} change={change} recall={recall} />
        <div role="group" aria-labelledby="payer">
          <span id="payer" className="label">支払った人</span>
          <div className="choices">
            {start.members.map(({ member, name }) => (
              <button key={member} type="button" aria-pressed={terms.payer === member} onClick={() => change({ payer: member })}>
                {name}
              </button>
            ))}
          </div>
        </div>
        <div role="group" aria-labelledby="shares">
          <div className="between">
            <span id="shares" className="label">負担</span>
            <span role="group" aria-label="分け方" className="splits">
              {(['equal', 'amounts', 'ratio'] as const).map((method) => (
                <button key={method} type="button" aria-pressed={split === method} onClick={() => change({ split: method })}>
                  {SPLITS[method]}
                </button>
              ))}
            </span>
          </div>
          <Shares
            members={start.members}
            split={split}
            sharing={sharing}
            values={split === 'equal' ? {} : values[split]}
            preview={preview}
            settled={settled}
            toggle={(member) =>
              setSharing((now) => (now.includes(member) ? now.filter((one) => one !== member) : [...now, member]))
            }
            fill={(member, value) => {
              if (split !== 'equal') setValues((now) => ({ ...now, [split]: { ...now[split], [member]: value } }));
            }}
          />
          {split === 'amounts' && preview?.rest && (
            <RestLine
              rest={preview.rest}
              nameOf={nameOf}
              fill={(member, value) => setValues((now) => ({ ...now, amounts: { ...now.amounts, [member]: value } }))}
            />
          )}
          <p className="note">貸し借りは、登録した後の額です。＋は受け取る額、−は払う額です。</p>
        </div>
        <div className="extras">
          <Day day={day} today={first.day} change={setDay} />
          <Memo memo={memo} change={setMemo} />
        </div>
      </fieldset>
      {calculation.remote.state === 'failed' && (
        <div className="failed" role="alert">
          <p>計算できませんでした。通信の状態を確かめてください。</p>
          <button type="button" onClick={calculation.reload}>もう一度計算する</button>
        </div>
      )}
      <div className="submit">
        {stage.state === 'unknown' ? (
          <button type="button" className="primary" onClick={() => void send(stage.request)}>
            もう一度確かめる
          </button>
        ) : (
          <>
            {preview?.problem && <p className="note" role="status">{PROBLEMS[preview.problem]}</p>}
            <button
              type="submit"
              className="primary"
              disabled={stage.state === 'sending' || !settled || preview?.problem !== null}
            >
              {stage.state === 'sending' ? '登録しています…' : '登録する'}
            </button>
          </>
        )}
      </div>
    </form>
  );
}

const REFUSALS: Record<NotRecorded, string> = {
  input: '入力を確かめてください。',
  membersChanged: '入力している間に、会計メンバーが変わりました。下は最新の内容です。確かめてから、もう一度押してください。',
  alreadyUsed: '別の内容の登録と重なりました。台帳を確かめてから、もう一度押してください。',
  cannotPost:
    'Bot が Discord の #会計 に投稿できません。Bot に、#会計 の閲覧・送信・履歴参照の権限を付けてから、もう一度押してください。',
  postingUnknown: 'Bot が Discord の #会計 に投稿できるか、確かめられませんでした。少し待ってから、もう一度押してください。',
  busy: 'ほかの記録と重なりました。もう一度押してください。',
};

const PROBLEMS: Record<InputProblem, string> = {
  title: '件名を入れてください。',
  amount: '金額を、1円以上の整数で入れてください。',
  payer: '支払った人を選んでください。',
  participants: '負担する人を選んでください。',
  ratios: '負担する人それぞれの比率を、0より大きい数で入れてください。',
  amounts: '負担する人それぞれの額を、0円以上の整数で入れてください。',
  mismatch: '負担の合計を、金額と同じにしてください。',
  day: '立替日を入れてください。',
  memo: 'メモを短くしてください。',
};

function Notice({ title, children }: { title: string; children: ReactNode }) {
  const notice = useRef<HTMLDivElement>(null);
  useEffect(() => {
    notice.current?.scrollIntoView({ block: 'center' });
  }, []);
  return (
    <div ref={notice} className="notice" role="alert">
      <b>{title}</b>
      <p>{children}</p>
    </div>
  );
}

function TitleAndAmount(props: {
  title: string;
  amount: string;
  change: (part: { title?: string; amount?: string }) => void;
  recall: (terms: TermsInput) => void;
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
      {searching && title.trim() && (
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

function Shares(props: {
  members: Candidate[];
  split: Split;
  sharing: string[];
  values: Record<string, string>;
  preview: ExpensePreview | undefined;
  settled: boolean;
  toggle: (member: string) => void;
  fill: (member: string, value: string) => void;
}) {
  const { members, split, sharing, values, preview, settled, toggle, fill } = props;
  return (
    <table className={split === 'ratio' ? 'shares wide' : 'shares'} aria-busy={!settled}>
      <thead>
        <tr>
          <th scope="col">負担する人</th>
          {split === 'ratio' && <th scope="col">比率</th>}
          <th scope="col">負担<wbr />（円）</th>
          <th scope="col">貸し借り<wbr />（円）</th>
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
                <label>
                  <input type="checkbox" checked={chosen} onChange={() => toggle(member)} />
                  {name}
                </label>
              </th>
              {split === 'ratio' && <td>{field('比率')}</td>}
              <td>{split === 'amounts' ? field('負担', rest) : chosen && (row ? digits(row.share) : '—')}</td>
              <td className="amount">{row ? digits(row.balance, true) : '—'}</td>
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

function Day({ day, today, change }: { day: string; today: string; change: (day: string) => void }) {
  const [changing, setChanging] = useState(false);
  if (changing) {
    return (
      <label>
        立替日
        <input type="date" value={day} onChange={(event) => change(event.target.value)} />
      </label>
    );
  }
  return (
    <span className="day">
      立替日 {shortDay(day)}
      {day === today && '（今日）'}
      <button type="button" className="plain" aria-label="立替日を変える" onClick={() => setChanging(true)}>
        変える
      </button>
    </span>
  );
}

function Memo({ memo, change }: { memo: string; change: (memo: string) => void }) {
  const [writing, setWriting] = useState(memo !== '');
  if (!writing) {
    return <button type="button" className="plain" onClick={() => setWriting(true)}>メモを足す</button>;
  }
  return (
    <label>
      メモ
      <textarea rows={3} maxLength={1000} value={memo} onChange={(event) => change(event.target.value)} />
    </label>
  );
}

function Result({ recorded, again }: { recorded: Recorded; again: () => void }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    window.scrollTo(0, 0);
    heading.current?.focus();
  }, []);
  return (
    <article className="detail">
      <h1 ref={heading} tabIndex={-1}>登録しました</h1>
      {!recorded.posted && (
        <div className="notice">
          <b>Discord への投稿は、まだです</b>
          <p>あとで自動で送り直します。登録し直す必要はありません。</p>
        </div>
      )}
      <LedgerRow line={recorded.line} />
      <Balances balances={recorded.balances} />
      <button type="button" onClick={again}>続けて登録する</button>
    </article>
  );
}
