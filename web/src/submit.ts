import type {
  CancelExpense,
  CorrectExpense,
  CreateRule,
  EndRule,
  NotRecorded,
  RegisterBill,
  RegisterExpense,
  SkipBill,
} from './api-types.ts';

/** 記録を確定する要求。 */
export type Request =
  | { path: '/api/expense'; body: RegisterExpense }
  | { path: '/api/expense/correct'; body: CorrectExpense }
  | { path: '/api/expense/cancel'; body: CancelExpense }
  | { path: '/api/recurring/register'; body: RegisterBill }
  | { path: '/api/recurring/skip'; body: SkipBill }
  | { path: '/api/recurring/new'; body: CreateRule }
  | { path: '/api/recurring/end'; body: EndRule };

export type Outcome =
  | { state: 'recorded'; result: unknown }
  /** 記録していない。 */
  | { state: 'refused'; reason: NotRecorded }
  | { state: 'loggedOut' }
  /** 通信が切れたか、サーバーが応えられず、記録できたか分からない。 */
  | { state: 'unknown' };

/** 要求を送る。同じ `operation` で送り直しても、1回だけ記録する。 */
export async function submit({ path, body }: Request, send: typeof fetch): Promise<Outcome> {
  try {
    const response = await send(path, { method: 'POST', body: JSON.stringify(body) });
    if (response.status === 200) return { state: 'recorded', result: await response.json() };
    if (response.status === 409) return { state: 'refused', reason: (await response.json()) as NotRecorded };
    return { state: response.status === 401 ? 'loggedOut' : 'unknown' };
  } catch {
    return { state: 'unknown' };
  }
}

/** 新しい操作の ID。16バイトの乱数を、URL で使える Base64（パディングなし）で書く。 */
export function newOperation(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  const text = btoa(String.fromCharCode(...bytes));
  return text.replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '');
}

/**
 * 断られた後に使う操作の ID。見ていた内容が変わったときは、確かめ直した別の操作として新しくする。
 * ほかの理由では、先に送った同じ操作がまだ処理中でも2件にならないように、替えない。
 */
export function nextOperation(operation: string, reason: NotRecorded): string {
  switch (reason) {
    case 'membersChanged':
    case 'recordChanged':
    case 'alreadyUsed':
      return newOperation();
    case 'input':
    case 'cannotPost':
    case 'postingUnknown':
    case 'busy':
      return operation;
  }
}
