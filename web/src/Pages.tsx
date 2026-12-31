import { LedgerPage } from './LedgerPage.tsx';
import { Link, Router } from './route.tsx';

const PAGES = [
  { path: '/', name: '台帳', under: ['/record', '/settlement'] },
  { path: '/recurring', name: '定期支払い', under: [] },
  { path: '/tasks', name: 'タスク', under: [] },
] as const;

export function Pages() {
  return (
    <Router>
      {(url) => {
        const current =
          PAGES.find(({ path, under }) => [path, ...under].some((known) => known === url.pathname)) ?? PAGES[0];
        return (
          <div className="frame">
            <nav aria-label="メニュー">
              {PAGES.map((page) => (
                <Link key={page.path} to={page.path} current={page === current}>
                  {page.name}
                </Link>
              ))}
            </nav>
            {current.path === '/' ? (
              <LedgerPage url={url} />
            ) : (
              <main className="empty">
                <h1>{current.name}</h1>
                <p className="note">この画面は、これから作ります。</p>
              </main>
            )}
          </div>
        );
      }}
    </Router>
  );
}
