export type Entrance =
  /** ログイン中。 */
  | 'open'
  /** ログインしていない（リンクも使えない）。 */
  | 'closed'
  /** 通信が切れたか、サーバーが応えられず、分からない。 */
  | 'unknown';

type Send = (path: string, init?: RequestInit) => Promise<{ status: number }>;

/** リンクの鍵を取り出し、アドレス欄と、戻る・進むの履歴から消す。 */
export function takeLinkKey(
  location: Pick<Location, 'pathname' | 'hash'>,
  history: Pick<History, 'replaceState'>,
): string | null {
  if (location.pathname !== '/login') return null;
  const key = location.hash.slice(1);
  // 書き換えると location の中身も変わるので、鍵は先に読む。
  history.replaceState(null, '', '/');
  return key || null;
}

/**
 * ログインを確かめる。リンクの鍵があれば、先に使う。
 * 応答を受け取れなかった鍵は使用済みかもしれないので、鍵が断られてもログインの有無を確かめる。
 */
export async function enter(linkKey: string | null, send: Send): Promise<Entrance> {
  try {
    if (linkKey !== null) {
      const { status } = await send('/api/login', { method: 'POST', body: linkKey });
      if (status === 204) return 'open';
      if (status !== 401) return 'unknown';
    }
    const { status } = await send('/api/session');
    if (status === 204) return 'open';
    return status === 401 ? 'closed' : 'unknown';
  } catch {
    return 'unknown';
  }
}
