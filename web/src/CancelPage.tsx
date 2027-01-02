import { useEffect } from 'react';
import type { ExpenseToChange, ReasonChoice } from './api-types.ts';
import { cancellationOf, useEntry } from './entry.tsx';
import { digits, grouped, longDay, REASONS } from './format.ts';
import { Loaded } from './LedgerPage.tsx';
import { useLatest, useRemote } from './remote.ts';
import { NOT_CHANGEABLE, Result, SettledNote, StageNotice, Submit, Unconfirmed } from './Stages.tsx';

interface CancelFields {
  choice: ReasonChoice | null;
  text: string;
}

/** 立替 `id` を取り消す画面。 */
export function CancelPage({ id }: { id: string }) {
  const { entry, recorded, sent, start, edit, send } = useEntry<CancelFields>(cancellationOf(id));
  const { remote, reload } = useRemote<ExpenseToChange>(`/api/expense/change?${new URLSearchParams({ id })}`, {
    moment: String(sent),
  });
  const latest = useLatest(remote);
  const empty = entry === null && recorded === null;
  useEffect(() => {
    if (latest) start({ choice: null, text: '' });
  }, [latest, empty, start]);
  if (recorded) return <Result title="取り消しました" recorded={recorded} />;
  if (entry && !latest && entry.stage.state !== 'editing') {
    return <Unconfirmed title="立替を取り消す" verb="取消" stage={entry.stage} retry={(request) => void send(request, entry.stage)} />;
  }
  if (!latest || !entry || (remote.state === 'missing' && entry.stage.state === 'editing')) {
    return <Loaded remote={remote} reload={reload} missing={NOT_CHANGEABLE}>{() => null}</Loaded>;
  }
  const { stage, operation } = entry;
  const { choice, text } = entry.fields;
  const { seen, input, members, cancelled, reasons, recurring } = latest;
  const payer = members.find(({ member }) => member === input.terms.payer)?.name;
  const unexplained = choice === 'other' && !text.trim();
  return (
    <article className="detail">
      <h1>立替を取り消す</h1>
      <div>
        <p>
          <b>{input.terms.title}</b>　{grouped(input.terms.amount)}円
        </p>
        <p className="note">
          {longDay(input.day)}　{payer}が支払い
        </p>
      </div>
      {seen.settled && <SettledNote />}
      <form className="entry" onSubmit={(event) => event.preventDefault()}>
        <StageNotice stage={stage} verb="取消" />
        <fieldset disabled={stage.state !== 'editing'}>
          <div role="group" aria-labelledby="reason">
            <span id="reason" className="label">取り消す理由</span>
            <div className="choices reasons">
              {reasons.map((reason) => (
                <button
                  key={reason}
                  type="button"
                  aria-pressed={choice === reason}
                  onClick={() => edit(() => ({ choice: reason }))}
                >
                  {REASONS[reason]}
                </button>
              ))}
            </div>
          </div>
          {recurring && (
            <p className="note">
              「{REASONS.noCharge}」を選ぶと、その回は請求なしになります。ほかの理由なら、その回は請求なしにはなりません。
            </p>
          )}
          {choice === 'other' && (
            <label>
              どうして取り消すか
              <input
                value={text}
                maxLength={200}
                autoComplete="off"
                onChange={(event) => edit(() => ({ text: event.target.value }))}
              />
            </label>
          )}
          <table className="shares">
            <thead>
              <tr>
                <th scope="col">貸し借り</th>
                <th scope="col">今（円）</th>
                <th scope="col">取り消した後（円）</th>
              </tr>
            </thead>
            <tbody>
              {cancelled.map(({ name, before, after }) => (
                <tr key={name}>
                  <th scope="row">{name}</th>
                  <td>{digits(before, true)}</td>
                  <td className="amount">{digits(after, true)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <p className="note">＋は受け取る額、−は払う額です。取り消しても、記録は台帳に残ります。</p>
        </fieldset>
        <Submit
          stage={stage}
          verb="取り消す"
          ready={choice !== null && !unexplained}
          problem={choice === null ? '理由を選んでください。' : unexplained ? '理由を書いてください。' : null}
          confirm={() =>
            choice &&
            void send({ path: '/api/expense/cancel', body: { operation, seen, reason: choice, text } }, stage)
          }
          retry={(request) => void send(request, stage)}
        />
      </form>
    </article>
  );
}
