import { type ReactNode, useEffect, useRef } from 'react';
import type { NotRecorded, Recorded } from './api-types.ts';
import type { Stage } from './entry.tsx';
import { Balances, LedgerRow } from './LedgerPage.tsx';
import type { Request } from './submit.ts';

export const NOT_CHANGEABLE = 'この立替は、もう取り消されているか、見つかりません。';

const REFUSALS: Record<NotRecorded, string> = {
  input: '入力を確かめてください。',
  membersChanged: '入力している間に、会計メンバーが変わりました。下は最新の内容です。確かめてから、もう一度押してください。',
  recordChanged: '見ている間に、内容が変わりました。最新の内容を確かめてから、もう一度押してください。',
  alreadyUsed: '別の内容の操作と重なりました。台帳を確かめてから、もう一度押してください。',
  cannotPost:
    'Bot が Discord の #会計 に投稿できません。Bot に、#会計 の閲覧・送信・履歴参照の権限を付けてから、もう一度押してください。',
  postingUnknown: 'Bot が Discord の #会計 に投稿できるか、確かめられませんでした。少し待ってから、もう一度押してください。',
  busy: 'ほかの記録と重なりました。もう一度押してください。',
};

export function Notice({ title, children }: { title: string; children: ReactNode }) {
  const notice = useRef<HTMLDivElement>(null);
  useEffect(() => {
    notice.current?.scrollIntoView({ block: 'center' });
  }, []);
  return (
    <div ref={notice} className="notice" role="alert">
      <b>{title}</b>
      <div>{children}</div>
    </div>
  );
}

export const SettledNote = () => <p className="note">精算済みの立替です。差額は次回の精算に入ります。</p>;

/** 確定できなかったときと、結果が分からないときの案内。 */
export function StageNotice({ stage, verb }: { stage: Stage; verb: string }) {
  if (stage.state === 'editing' && stage.refused) {
    return <Notice title={`まだ${verb}していません`}>{REFUSALS[stage.refused]}</Notice>;
  }
  if (stage.state === 'unknown') {
    return (
      <Notice title={`${verb}できたか分かりません`}>
        通信が切れたか、サーバーが応えませんでした。何度確かめても、記録は1件だけです。
      </Notice>
    );
  }
  return null;
}

/** 画面の下に置く、確定のボタン。結果が分からないときは、確かめるボタンだけにする。 */
export function Submit(props: {
  stage: Stage;
  verb: string;
  ready: boolean;
  /** まだ確定できない理由か、確定する前に知っておくこと。 */
  problem: string | false | null | undefined;
  confirm: () => void;
  retry: (request: Request) => void;
}) {
  const { stage, verb, ready, problem, confirm, retry } = props;
  return (
    <div className="submit">
      {stage.state === 'unknown' ? (
        <button type="button" className="primary" onClick={() => retry(stage.request)}>
          もう一度確かめる
        </button>
      ) : (
        <>
          {problem && <p className="note" role="status">{problem}</p>}
          <button type="button" className="primary" disabled={stage.state !== 'editing' || !ready} onClick={confirm}>
            {stage.state === 'sending' ? '送っています…' : verb}
          </button>
        </>
      )}
    </div>
  );
}

/** 立替の今の内容が読めなくても、送った結果だけは確かめられる画面。 */
export function Unconfirmed(props: {
  title: string;
  verb: string;
  stage: Stage;
  retry: (request: Request) => void;
}) {
  const { title, verb, stage, retry } = props;
  return (
    <article className="detail">
      <h1>{title}</h1>
      <StageNotice stage={stage} verb={verb} />
      <Submit stage={stage} verb={verb} ready={false} problem={null} confirm={() => {}} retry={retry} />
    </article>
  );
}

/** 確定できたことと、Discord に投稿できたか。 */
export function Done({ title, posted, children }: { title: string; posted: boolean; children: ReactNode }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    window.scrollTo(0, 0);
    heading.current?.focus();
  }, []);
  return (
    <article className="detail">
      <h1 ref={heading} tabIndex={-1}>{title}</h1>
      {!posted && (
        <div className="notice">
          <b>Discord への投稿は、まだです</b>
          <p>あとで自動で送り直します。もう一度操作する必要はありません。</p>
        </div>
      )}
      {children}
    </article>
  );
}

export function Result(props: { title: string; recorded: Recorded; children?: ReactNode }) {
  const { title, recorded, children } = props;
  return (
    <Done title={title} posted={recorded.posted}>
      <LedgerRow line={recorded.line} />
      <Balances balances={recorded.balances} />
      {children}
    </Done>
  );
}
