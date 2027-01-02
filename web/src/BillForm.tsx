import { useEffect } from 'react';
import type { BillEntry } from './api-types.ts';
import { billOf, type ExpenseFields, fieldsOf, useEntry } from './entry.tsx';
import { Form } from './ExpensePage.tsx';
import { Notice, StageNotice, Submit } from './Stages.tsx';

export interface BillFields extends ExpenseFields {
  /** 金額だけでなく、件名や負担も変える。 */
  whole: boolean;
  /** 最後に押したのが［今回は請求なし］か。 */
  skipping: boolean;
  /** 入力を始めたときに見ていた回。 */
  seen: BillEntry['seen'];
}

export const billFieldsOf = ({ input, seen }: BillEntry): BillFields => ({
  ...fieldsOf(input),
  whole: false,
  skipping: false,
  seen,
});

/** 確定の途中の案内で使う、操作の名前。 */
export const billVerb = ({ skipping }: BillFields) => (skipping ? '請求なしに' : '登録');

/** まだ立替のない回を、登録するか請求なしにする。 */
export function BillForm(props: {
  rule: string;
  month: string;
  /** 額が決まっている費用。設定のとおりに登録する。 */
  fixed: boolean;
  /** まだ予定日の前か。 */
  scheduled: boolean;
  latest: BillEntry;
}) {
  const { rule, month, fixed, scheduled, latest } = props;
  const address = billOf(rule, month);
  const { entry, start, edit, send } = useEntry<BillFields>(address);
  useEffect(() => start(billFieldsOf(latest)), [latest, start]);
  if (!entry) return null;
  const { stage, operation, fields } = entry;
  const { seen, canRegister, canSkip } = latest;
  const { whole } = fields;
  const verb = billVerb(fields);
  const changed = stage.state === 'editing' && (fields.seen.event !== seen.event || fields.seen.skip !== seen.skip);
  const skip = () => {
    edit(() => ({ skipping: true }));
    void send({ path: '/api/recurring/skip', body: { operation, seen } }, stage);
  };
  return (
    <>
      {changed && (
        <Notice title="この回は、入力している間に変わりました">
          上が今の状態です。まだ何も記録していません。
          <span className="actions">
            <button type="button" onClick={() => edit(() => ({ seen }))}>このまま続ける</button>
          </span>
        </Notice>
      )}
      {canRegister ? (
        <Form
          address={address}
          entry={entry}
          members={latest.members}
          today={null}
          kind="bill"
          parts={fixed ? 'none' : whole ? 'all' : 'amount'}
          verb="登録"
          stageVerb={verb}
          blocked={changed}
          previewed={(input) => ({
            path: '/api/recurring/register/preview',
            body: { rule, month, input: fixed ? null : input },
          })}
          request={(input) => ({
            path: '/api/recurring/register',
            body: { operation, seen, input: fixed ? null : input },
          })}
          sending={() => edit(() => ({ skipping: false }))}
        >
          {!fixed &&
            (whole ? (
              <p className="note">
                変えた内容は、この回だけに使います。
                <button
                  type="button"
                  className="plain"
                  disabled={changed}
                  onClick={() =>
                    edit(({ terms: { amount } }) => {
                      const settings = billFieldsOf(latest);
                      return { ...settings, terms: { ...settings.terms, amount } };
                    })
                  }
                >
                  いつもの内容に戻す
                </button>
              </p>
            ) : (
              <button type="button" className="plain" onClick={() => edit(() => ({ whole: true }))}>
                その月だけ内容を変える
              </button>
            ))}
        </Form>
      ) : (
        <StageNotice stage={stage} verb={verb} />
      )}
      {stage.state === 'unknown'
        ? !canRegister && (
            <Submit
              stage={stage}
              verb={verb}
              ready={false}
              problem={null}
              confirm={skip}
              retry={(request) => void send(request, stage)}
            />
          )
        : canSkip && (
            <div className="skip">
              <button type="button" disabled={stage.state !== 'editing' || changed} onClick={skip}>
                今回は請求なし
              </button>
              {(canRegister || scheduled) && (
                <p className="note">
                  {fixed && scheduled && '押すと、予定日になっても登録しません。'}
                  請求なしにした後でも、登録し直せます。
                </p>
              )}
            </div>
          )}
    </>
  );
}
