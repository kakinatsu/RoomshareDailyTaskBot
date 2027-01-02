import { createContext, useCallback, useContext, useEffect, useState } from 'react';

/** ログインの期限が切れたときに `expired` を呼ぶ。入り直すと `visit` が変わる。 */
export const Login = createContext<{ visit: number; expired: () => void }>({ visit: 0, expired: () => {} });

export type Remote<T> =
  | { state: 'loading' }
  | {
      state: 'ready';
      content: T;
      /** 次の内容を読んでいる間は、前の内容。 */
      stale: boolean;
      /** この内容を求めたときに送った本文。 */
      body: string | undefined;
    }
  | { state: 'missing' }
  | { state: 'unreadable' }
  | { state: 'failed' };

/**
 * `path` の内容を読む。`body` があれば、それを送って答えを読む。
 * 画面に戻ってきたとき、ログインし直したとき、`moment` が変わったときにも読み直す。
 */
export function useRemote<T>(
  path: string,
  { moment, body }: { moment?: string; body?: string } = {},
): { remote: Remote<T>; reload: () => void } {
  const { visit, expired } = useContext(Login);
  const [remote, setRemote] = useState<Remote<T>>({ state: 'loading' });
  const [round, setRound] = useState({});
  const reload = useCallback(() => setRound({}), []);

  useEffect(() => {
    const abort = new AbortController();
    setRemote((now) => (now.state === 'ready' ? { ...now, stale: true } : { state: 'loading' }));
    read<T>(path, body, abort.signal).then(
      (next) => {
        if (abort.signal.aborted) return;
        if (next === 'loggedOut') expired();
        else setRemote(next);
      },
      () => {
        if (!abort.signal.aborted) setRemote({ state: 'failed' });
      },
    );
    return () => abort.abort();
  }, [path, body, moment, round, visit, expired]);

  useEffect(() => {
    const returned = () => {
      if (document.visibilityState === 'visible') reload();
    };
    document.addEventListener('visibilitychange', returned);
    return () => document.removeEventListener('visibilitychange', returned);
  }, [reload]);

  return { remote, reload };
}

/** 最後に読めた内容。読み直しに失敗しても、入力の途中の画面は閉じない。 */
export function useLatest<T>(remote: Remote<T>): T | null {
  const [latest, setLatest] = useState<T | null>(null);
  useEffect(() => {
    if (remote.state === 'ready') setLatest(remote.content);
  }, [remote]);
  return latest;
}

async function read<T>(
  path: string,
  body: string | undefined,
  signal: AbortSignal,
): Promise<Remote<T> | 'loggedOut'> {
  const response = await fetch(path, body === undefined ? { signal } : { signal, method: 'POST', body });
  if (response.status === 401) return 'loggedOut';
  if (response.status === 400) return { state: 'unreadable' };
  if (response.status === 404) return { state: 'missing' };
  if (!response.ok) return { state: 'failed' };
  return { state: 'ready', content: (await response.json()) as T, stale: false, body };
}
