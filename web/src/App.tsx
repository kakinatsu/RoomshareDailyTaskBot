import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { enter, type Entrance } from './entrance.ts';
import { LoginGuide } from './LoginGuide.tsx';
import { Pages } from './Pages.tsx';
import { Login } from './remote.ts';

const send = (path: string, init?: RequestInit) => fetch(path, init);

export function App({ linkKey }: { linkKey: string | null }) {
  const [entrance, setEntrance] = useState<Entrance | 'checking'>('checking');
  /** ログインできた回数。 */
  const [visit, setVisit] = useState(0);
  const running = useRef<Promise<Entrance> | null>(null);

  // 同じ鍵を同時に2回送ると片方が断られるので、確かめる要求は1つずつにする。
  const check = useCallback(() => {
    running.current ??= enter(linkKey, send).finally(() => {
      running.current = null;
    });
    void running.current.then((found) => {
      setEntrance(found);
      if (found === 'open') setVisit((count) => count + 1);
    });
  }, [linkKey]);

  useEffect(check, [check]);
  const login = useMemo(() => ({ visit, expired: () => setEntrance('closed') }), [visit]);

  return (
    <>
      <Entry entrance={entrance} resuming={visit > 0} check={check} />
      {/* 期限が切れても閉じず、入力の途中の内容を、ログインし直すまで残す。 */}
      {visit > 0 && (
        <div hidden={entrance !== 'open'}>
          <Login value={login}>
            <Pages />
          </Login>
        </div>
      )}
    </>
  );
}

function Entry(props: { entrance: Entrance | 'checking'; resuming: boolean; check: () => void }) {
  const { entrance, resuming, check } = props;
  switch (entrance) {
    case 'open':
      return null;
    case 'checking':
      return <p className="center" role="status">確かめています…</p>;
    case 'closed':
      return <LoginGuide resuming={resuming} onReturn={check} />;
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
