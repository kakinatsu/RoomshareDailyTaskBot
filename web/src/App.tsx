import { useCallback, useEffect, useRef, useState } from 'react';
import { enter, type Entrance } from './entrance.ts';
import { LoginGuide } from './LoginGuide.tsx';
import { Pages } from './Pages.tsx';
import { LoggedOut } from './remote.ts';

const send = (path: string, init?: RequestInit) => fetch(path, init);

export function App({ linkKey }: { linkKey: string | null }) {
  const [entrance, setEntrance] = useState<Entrance | 'checking'>('checking');
  const running = useRef<Promise<Entrance> | null>(null);

  // 同じ鍵を同時に2回送ると片方が断られるので、確かめる要求は1つずつにする。
  const check = useCallback(() => {
    running.current ??= enter(linkKey, send).finally(() => {
      running.current = null;
    });
    void running.current.then(setEntrance);
  }, [linkKey]);

  useEffect(check, [check]);
  const expired = useCallback(() => setEntrance('closed'), []);

  switch (entrance) {
    case 'checking':
      return <p className="center" role="status">確かめています…</p>;
    case 'open':
      return (
        <LoggedOut value={expired}>
          <Pages />
        </LoggedOut>
      );
    case 'closed':
      return <LoginGuide onReturn={check} />;
    case 'unknown':
      return (
        <main className="center">
          <h1>つながりませんでした</h1>
          <p>通信の状態を確かめて、もう一度試してください。</p>
          <button type="button" className="primary" onClick={check}>もう一度確かめる</button>
        </main>
      );
  }
}
