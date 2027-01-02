import { createContext, type ReactNode, useContext, useEffect, useMemo, useState } from 'react';
import type { Candidate, ExpenseInput, ExpenseToChange, NotRecorded, Recorded, Split, TermsInput } from './api-types.ts';
import { newOperation, nextOperation, type Request, submit } from './submit.ts';
import { Login } from './remote.ts';

export const NEW_EXPENSE = '/expense/new';
export const correctionOf = (record: string) => `/expense/correct?${new URLSearchParams({ id: record })}`;
/** 定期支払いの回の画面。どの月の表から開いても、同じ入力を使う。 */
export const billOf = (rule: string, month: string) => `/recurring?${new URLSearchParams({ rule, of: month })}`;

/** 画面を開いているアドレスの、入力の置き場所。 */
export function entryAddress({ pathname, search, searchParams }: URL): string {
  const rule = searchParams.get('rule');
  const of = searchParams.get('of');
  return pathname === '/recurring' && rule && of ? billOf(rule, of) : pathname + search;
}

export const cancellationOf = (record: string) => `/expense/cancel?${new URLSearchParams({ id: record })}`;

export const NEW_RULE = '/recurring/new';
export const endingOf = (rule: string) => `/recurring/end?${new URLSearchParams({ rule })}`;

/** 金額と比率で分けるときに、一人ずつ打った値。分け方を変えて戻しても残す。 */
type Values = Record<Exclude<Split, 'equal'>, Record<string, string>>;

/** 登録・訂正の入力。 */
export interface ExpenseFields {
  terms: Omit<TermsInput, 'shares'>;
  sharing: string[];
  values: Values;
  day: string;
  memo: string;
  /** 金額だけでなく、件名や負担も変える。 */
  whole: boolean;
  /** 訂正の理由。 */
  reason: string;
  /** 訂正では、入力を始めたときに見ていた立替。 */
  origin: ExpenseToChange | null;
}

export function fieldsOf({ terms, day, memo }: ExpenseInput, origin: ExpenseToChange | null = null): ExpenseFields {
  const blank: Values = { ratio: {}, amounts: {} };
  // 定期支払いの訂正は、金額だけの欄から始める。一人ずつ額を決めていれば、金額だけでは合計が合わない。
  const whole = !origin?.recurring || terms.split === 'amounts';
  return { ...withTerms({ values: blank }, terms), day, memo, whole, reason: '', origin };
}

/** 件名・金額・支払った人・分け方を、`input` のものに替える。 */
export function withTerms({ values }: Pick<ExpenseFields, 'values'>, input: TermsInput) {
  const { shares, ...terms } = input;
  const { split } = terms;
  return {
    terms,
    sharing: shares.map(({ member }) => member),
    values:
      split === 'equal'
        ? values
        : { ...values, [split]: Object.fromEntries(shares.map(({ member, value }) => [member, value])) },
  };
}

/** 打った内容のうち、件名・金額・支払った人・負担を、送る形にする。 */
export function termsOf({ terms, sharing, values }: ExpenseFields, members: Candidate[]): TermsInput {
  const { split } = terms;
  return {
    ...terms,
    shares: members
      .filter(({ member }) => sharing.includes(member))
      .map(({ member }) => ({ member, value: split === 'equal' ? '' : (values[split][member] ?? '') })),
  };
}

export type Stage =
  | { state: 'editing'; refused: NotRecorded | null }
  | { state: 'sending' }
  /** 送ったが、記録できたか分からない。確かめるときは、同じ要求を送り直す。 */
  | { state: 'unknown'; request: Request };

/** 確定する前の入力。 */
export interface Entry<F> {
  fields: F;
  /** 利用者が変えたか。変えるまでは、初期値を最新のものに入れ替える。 */
  touched: boolean;
  stage: Stage;
  operation: string;
}

interface Kept {
  entries: Record<string, Entry<unknown>>;
  recorded: Record<string, unknown>;
  /** 送った回数。結果が返るたびに増える。 */
  sent: number;
}

interface Keeper {
  kept: Kept;
  change: (address: string, next: (now: Entry<unknown> | undefined) => Entry<unknown> | undefined) => void;
  /** `before` は、ログインが切れていたときに戻す段階。 */
  send: (address: string, request: Request, before: Stage) => Promise<void>;
  /** 記録できたものを見終えた。 */
  close: (address: string) => void;
  discard: (address: string) => void;
}

const Context = createContext<Keeper | null>(null);

function useKeeper(): Keeper {
  const keeper = useContext(Context);
  if (!keeper) throw new Error('EntryKeeper の外では使えない');
  return keeper;
}

export const useSent = () => useKeeper().kept.sent;

/** 画面 `address` の入力と結果。1つの画面では、いつも同じ型 `F` と `R` で使う。 */
export function useEntry<F, R = Recorded>(address: string) {
  const { kept, change, send, close, discard } = useKeeper();
  const actions = useMemo(() => {
    const begin = (fields: F): Entry<F> => ({
      fields,
      touched: false,
      stage: { state: 'editing', refused: null },
      operation: newOperation(),
    });
    return {
      /** まだ何も変えていなければ、初期値を入れる。 */
      start: (fields: F) => change(address, (now) => (now?.touched ? now : begin(fields))),
      /** 打った内容を捨てて、`fields` から始め直す。 */
      restart: (fields: F) => change(address, () => begin(fields)),
      edit: (part: (now: F) => Partial<F>) =>
        change(
          address,
          (now) => now && { ...now, touched: true, fields: { ...(now.fields as F), ...part(now.fields as F) } },
        ),
      send: (request: Request, before: Stage) => send(address, request, before),
      close: () => close(address),
      /** 打った内容を捨てる。 */
      discard: () => discard(address),
    };
  }, [address, change, send, close, discard]);
  return {
    entry: (kept.entries[address] as Entry<F> | undefined) ?? null,
    /** 最後に記録できたもの。 */
    recorded: (kept.recorded[address] as R | undefined) ?? null,
    sent: kept.sent,
    ...actions,
  };
}

const without = <T,>(all: Record<string, T>, address: string): Record<string, T> =>
  Object.fromEntries(Object.entries(all).filter(([one]) => one !== address));

/** 立替の入力と、送った結果を持つ。ほかの画面を見て戻っても、続きから使えるようにする。 */
export function EntryKeeper({ address, children }: { address: string; children: ReactNode }) {
  const { expired } = useContext(Login);
  const [kept, setKept] = useState<Kept>({ entries: {}, recorded: {}, sent: 0 });

  const actions = useMemo(() => {
    const change: Keeper['change'] = (at, next) =>
      setKept((now) => {
        const entry = next(now.entries[at]);
        return entry ? { ...now, entries: { ...now.entries, [at]: entry } } : now;
      });
    const stage = (at: string, next: Stage) => change(at, (now) => now && { ...now, touched: true, stage: next });
    const send: Keeper['send'] = async (at, request, before) => {
      stage(at, { state: 'sending' });
      const outcome = await submit(request, fetch);
      switch (outcome.state) {
        case 'recorded':
          setKept((now) => ({
            ...now,
            entries: without(now.entries, at),
            recorded: { ...now.recorded, [at]: outcome.result },
          }));
          break;
        case 'refused':
          change(
            at,
            (now) =>
              now && {
                ...now,
                stage: { state: 'editing', refused: outcome.reason },
                operation: nextOperation(now.operation, outcome.reason),
              },
          );
          break;
        case 'loggedOut':
          stage(at, before);
          expired();
          return;
        case 'unknown':
          stage(at, { state: 'unknown', request });
      }
      setKept((now) => ({ ...now, sent: now.sent + 1 }));
    };
    const close: Keeper['close'] = (at) => setKept((now) => ({ ...now, recorded: without(now.recorded, at) }));
    const discard: Keeper['discard'] = (at) => setKept((now) => ({ ...now, entries: without(now.entries, at) }));
    return { change, send, close, discard };
  }, [expired]);

  // 結果の画面を離れたら、次に開いたときは入力から始める。
  useEffect(() => {
    setKept((now) => {
      const shown = now.recorded[address];
      return { ...now, recorded: shown ? { [address]: shown } : {} };
    });
  }, [address]);

  return <Context value={{ kept, ...actions }}>{children}</Context>;
}
