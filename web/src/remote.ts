import { createContext, useCallback, useContext, useEffect, useState } from 'react';

/** ログインの期限が切れたときに呼ぶ。 */
export const LoggedOut = createContext<() => void>(() => {});

export type Remote<T> =
  | { state: 'loading' }
  | { state: 'ready'; content: T; /** 次の内容を読んでいる間は、前の内容。 */ stale: boolean }
  | { state: 'missing' }
  | { state: 'unreadable' }
  | { state: 'failed' };

/** `path` の内容を読む。画面に戻ってきたときと、`moment` が変わったときにも読み直す。 */
export function useRemote<T>(path: string, moment?: string): { remote: Remote<T>; reload: () => void } {
  const loggedOut = useContext(LoggedOut);
  const [remote, setRemote] = useState<Remote<T>>({ state: 'loading' });
  const [round, setRound] = useState({});
  const reload = useCallback(() => setRound({}), []);

  useEffect(() => {
    const abort = new AbortController();
    setRemote((now) => (now.state === 'ready' ? { ...now, stale: true } : { state: 'loading' }));
    read<T>(path, abort.signal).then(
      (next) => {
        if (abort.signal.aborted) return;
        if (next === 'loggedOut') loggedOut();
        else setRemote(next);
      },
      () => {
        if (!abort.signal.aborted) setRemote({ state: 'failed' });
      },
    );
    return () => abort.abort();
  }, [path, moment, round, loggedOut]);

  useEffect(() => {
    const returned = () => {
      if (document.visibilityState === 'visible') reload();
    };
    document.addEventListener('visibilitychange', returned);
    return () => document.removeEventListener('visibilitychange', returned);
  }, [reload]);

  return { remote, reload };
}

async function read<T>(path: string, signal: AbortSignal): Promise<Remote<T> | 'loggedOut'> {
  const response = await fetch(path, { signal });
  if (response.status === 401) return 'loggedOut';
  if (response.status === 400) return { state: 'unreadable' };
  if (response.status === 404) return { state: 'missing' };
  if (!response.ok) return { state: 'failed' };
  return { state: 'ready', content: (await response.json()) as T, stale: false };
}
