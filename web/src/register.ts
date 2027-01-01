import type { NotRecorded, Recorded, RegisterExpense } from './api-types.ts';

export type Outcome =
  | { state: 'recorded'; result: Recorded }
  /** 登録していない。 */
  | { state: 'refused'; reason: NotRecorded }
  | { state: 'loggedOut' }
  /** 通信が切れたか、サーバーが応えられず、登録できたか分からない。 */
  | { state: 'unknown' };

/** 立替を登録する。同じ `operation` で送り直しても、登録は1件だけになる。 */
export async function register(request: RegisterExpense, send: typeof fetch): Promise<Outcome> {
  try {
    const response = await send('/api/expense', { method: 'POST', body: JSON.stringify(request) });
    if (response.status === 200) return { state: 'recorded', result: (await response.json()) as Recorded };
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
