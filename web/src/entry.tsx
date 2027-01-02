import { createContext, type ReactNode, useContext, useEffect, useMemo, useState } from 'react';
import type { ExpenseInput, NotRecorded, Recorded, RegisterExpense, Split, TermsInput } from './api-types.ts';
import { newOperation, nextOperation, register } from './register.ts';
import { Login } from './remote.ts';

export const NEW_EXPENSE = '/expense/new';

/** 金額と比率で分けるときに、一人ずつ打った値。分け方を変えて戻しても残す。 */
type Values = Record<Exclude<Split, 'equal'>, Record<string, string>>;

export type Stage =
  | { state: 'editing'; refused: NotRecorded | null }
  | { state: 'sending' }
  /** 送ったが、登録できたか分からない。確かめるときは、同じ要求を送り直す。 */
  | { state: 'unknown'; request: RegisterExpense };

/** 登録する前の入力。 */
export interface Entry {
  /** 利用者が変えたか。変えるまでは、初期値を最新のものに入れ替える。 */
  touched: boolean;
  terms: Omit<TermsInput, 'shares'>;
  sharing: string[];
  values: Values;
  day: string;
  memo: string;
  stage: Stage;
  operation: string;
}

export function begin({ terms, day, memo }: ExpenseInput): Entry {
  const blank: Values = { ratio: {}, amounts: {} };
  return {
    touched: false,
    ...withTerms({ values: blank }, terms),
    day,
    memo,
    stage: { state: 'editing', refused: null },
    operation: newOperation(),
  };
}

/** 件名・金額・支払った人・分け方を、`input` のものに替える。 */
export function withTerms({ values }: Pick<Entry, 'values'>, input: TermsInput) {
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

interface Entering {
  entry: Entry | null;
  /** 最後に登録できたもの。 */
  recorded: Recorded | null;
  /** 送った回数。結果が返るたびに増える。 */
  sent: number;
  start: (input: ExpenseInput) => void;
  edit: (change: (now: Entry) => Partial<Entry>) => void;
  /** `before` は、ログインが切れていたときに戻す段階。 */
  send: (request: RegisterExpense, before: Stage) => Promise<void>;
  /** 登録できたものを見終えた。 */
  close: () => void;
}

const Context = createContext<Entering | null>(null);

export function useEntry(): Entering {
  const entering = useContext(Context);
  if (!entering) throw new Error('EntryKeeper の外では使えない');
  return entering;
}

/** 立替の入力と、送った結果を持つ。ほかの画面を見て戻っても、続きから使えるようにする。 */
export function EntryKeeper({ path, children }: { path: string; children: ReactNode }) {
  const { expired } = useContext(Login);
  const [entry, setEntry] = useState<Entry | null>(null);
  const [recorded, setRecorded] = useState<Recorded | null>(null);
  const [sent, setSent] = useState(0);

  const actions = useMemo(() => {
    const edit: Entering['edit'] = (change) => setEntry((now) => now && { ...now, touched: true, ...change(now) });
    return {
      edit,
      start: (input: ExpenseInput) => setEntry((now) => (now?.touched ? now : begin(input))),
      close: () => setRecorded(null),
      send: async (request: RegisterExpense, before: Stage) => {
        edit(() => ({ stage: { state: 'sending' } }));
        const outcome = await register(request, fetch);
        switch (outcome.state) {
          case 'recorded':
            setRecorded(outcome.result);
            setEntry(null);
            break;
          case 'refused':
            edit(({ operation }) => ({
              stage: { state: 'editing', refused: outcome.reason },
              operation: nextOperation(operation, outcome.reason),
            }));
            break;
          case 'loggedOut':
            edit(() => ({ stage: before }));
            expired();
            return;
          case 'unknown':
            edit(() => ({ stage: { state: 'unknown', request } }));
        }
        setSent((now) => now + 1);
      },
    };
  }, [expired]);

  useEffect(() => {
    if (path !== NEW_EXPENSE) actions.close();
  }, [path, actions]);

  return <Context value={{ entry, recorded, sent, ...actions }}>{children}</Context>;
}
