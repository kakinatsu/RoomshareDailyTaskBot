import { type MouseEvent, useEffect, useState } from 'react';

const PAGES = [
  { path: '/', name: '台帳' },
  { path: '/recurring', name: '定期支払い' },
  { path: '/tasks', name: 'タスク' },
] as const;

export function Pages() {
  const [path, setPath] = useState(window.location.pathname);
  useEffect(() => {
    const moved = () => setPath(window.location.pathname);
    window.addEventListener('popstate', moved);
    return () => window.removeEventListener('popstate', moved);
  }, []);

  const go = (event: MouseEvent<HTMLAnchorElement>, to: string) => {
    // 新しいタブで開く操作は、ブラウザーに任せる。
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    if (to !== path) window.history.pushState(null, '', to);
    setPath(to);
  };

  const current = PAGES.find((page) => page.path === path) ?? PAGES[0];
  return (
    <div className="frame">
      <nav aria-label="メニュー">
        {PAGES.map((page) => (
          <a
            key={page.path}
            href={page.path}
            aria-current={page === current ? 'page' : undefined}
            onClick={(event) => go(event, page.path)}
          >
            {page.name}
          </a>
        ))}
      </nav>
      <main>
        <h1>{current.name}</h1>
        <p className="note">この画面は、これから作ります。</p>
      </main>
    </div>
  );
}
